"""Synthetic account controls through pinned Telegram constructors and SDK steps."""
import asyncio
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.plugin import AuthFlow
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from telegram_plugin import account_controls as controls
from telegram_plugin.plugin import TelegramPlugin


def fixture(client):
    plugin = TelegramPlugin()
    account = SimpleNamespace(id="owner", running=True, state="connected", data={"client": client})
    plugin.accounts[account.id] = account
    return plugin, account


def test_privacy_projects_only_simple_rules_and_refuses_to_replace_exceptions():
    async def run():
        calls = []

        async def client(request):
            request = BinaryReader(bytes(request)).tgread_object()
            calls.append(request)
            if isinstance(request, functions.account.SetPrivacyRequest):
                assert type(request.key) is tl.InputPrivacyKeyProfilePhoto
                assert [type(rule) for rule in request.rules] == [tl.InputPrivacyValueDisallowAll]
                return tl.account.PrivacyRules([tl.PrivacyValueDisallowAll()], [], [])
            if type(request.key) is tl.InputPrivacyKeyPhoneNumber:
                return tl.account.PrivacyRules([tl.PrivacyValueAllowUsers([500]), tl.PrivacyValueDisallowAll()], [], [])
            return tl.account.PrivacyRules([tl.PrivacyValueAllowContacts(), tl.PrivacyValueDisallowAll()], [], [])

        plugin, account = fixture(client)
        result = await plugin.get_privacy(account, dto.AccountParams(account_id=account.id))
        assert "phone_number" not in [rule.key for rule in result.rules]
        assert next(rule for rule in result.rules if rule.key == "profile_photo").value == "contacts"
        with pytest.raises(rpc.NotSupported):
            await plugin.set_privacy(account, dto.PrivacySetParams(account_id=account.id, key="phone_number", value="everybody"))
        assert not any(isinstance(request, functions.account.SetPrivacyRequest) for request in calls)
        await plugin.set_privacy(account, dto.PrivacySetParams(account_id=account.id, key="profile_photo", value="nobody"))
        assert sum(isinstance(request, functions.account.SetPrivacyRequest) for request in calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def password_state(enabled=False, *, passport=False):
    algo = controls.PASSWORD_ALGO(b"salt1", b"salt2", 3, b"p")
    state = tl.account.Password(algo, tl.SecurePasswordKdfAlgoUnknown(), b"random", has_recovery=enabled,
        has_secure_values=passport, has_password=enabled, current_algo=algo if enabled else None,
        srp_B=b"server" if enabled else None, srp_id=1 if enabled else None)
    return BinaryReader(bytes(state)).tgread_object()


@pytest.mark.parametrize("invalidate", [False, True])
def test_two_factor_email_requires_native_confirmation_and_retries_only_the_code(monkeypatch, invalidate):
    monkeypatch.setattr(controls.password, "compute_digest", lambda algo, secret: b"synthetic-digest")

    async def run():
        confirmed = False
        writes = []
        steps = asyncio.Queue()

        async def client(request):
            nonlocal confirmed
            if isinstance(request, functions.account.GetPasswordRequest):
                return password_state(confirmed)
            request = BinaryReader(bytes(request)).tgread_object()
            writes.append(type(request))
            if isinstance(request, functions.account.UpdatePasswordSettingsRequest):
                assert request.new_settings.new_password_hash == b"synthetic-digest"
                assert isinstance(request.password, tl.InputCheckPasswordEmpty)
                raise tg.EmailUnconfirmedError(request, capture=5)
            assert isinstance(request, functions.account.ConfirmPasswordEmailRequest)
            if request.code != "54321":
                raise tg.CodeInvalidError(request)
            confirmed = True
            return True

        plugin, account = fixture(client)
        account.auth_step = steps.put
        flow = AuthFlow(account, controls.FLOW)
        account.flow = {controls.FLOW: flow}.__getitem__
        params = dto.TwoFactorSetParams(account_id=account.id, new_password="test-only", email="fixture@example.invalid")
        task = asyncio.create_task(plugin.set_two_factor(account, params))
        first = await steps.get()
        assert first.flow == "two_factor" and first.kind == "email_code" and first.min_length == first.max_length == 5
        assert not task.done()
        if invalidate:
            controls.invalidate(account)
            assert not flow.submit(first.step_id, "54321")
            with pytest.raises(rpc.NetworkError) as caught:
                await task
            assert caught.value.data["reason"] == "outcome_unknown"
            await controls.drain(account)
            assert "account_controls_email_flow" not in account.data
            assert "account_controls_write" not in account.data and steps.empty()
            assert writes == [functions.account.UpdatePasswordSettingsRequest]
            return
        assert flow.submit(first.step_id, "12345")
        second = await steps.get()
        assert second.kind == "email_code" and second.error and second.step_id != first.step_id
        assert not flow.submit(first.step_id, "54321")
        assert flow.submit(second.step_id, "54321")
        assert (await steps.get()).kind == "done"
        await task
        assert writes == [functions.account.UpdatePasswordSettingsRequest,
                          functions.account.ConfirmPasswordEmailRequest,
                          functions.account.ConfirmPasswordEmailRequest]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_two_factor_refuses_to_touch_telegram_passport():
    async def run():
        async def client(request):
            assert isinstance(request, functions.account.GetPasswordRequest)
            return password_state(True, passport=True)

        plugin, account = fixture(client)
        state = await plugin.get_two_factor(account, dto.AccountParams(account_id=account.id))
        assert state["enabled"] is True and state["ext"]["telegram"]["two_factor_limit"] == "passport"
        with pytest.raises(rpc.NotSupported):
            await plugin.set_two_factor(account, dto.TwoFactorSetParams(account_id=account.id, current_password="test-only"))
    asyncio.run(asyncio.wait_for(run(), 5))
