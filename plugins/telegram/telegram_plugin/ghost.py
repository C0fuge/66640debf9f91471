"""Report an offline preference through Telegram's account status RPC."""

import asyncio

from contact_hub_sdk import errors as rpc
from telethon import functions

from .session import platform_errors


CAPABILITY = {"presence": "best_effort"}


def supported(plugin):
    core = plugin.core_api_version
    native = plugin.api_version.split(".", 2)
    return (core is not None and core[0] == 1 and core[1] >= 17
            and len(native) == 3 and native[0] == "1" and native[1].isdigit() and int(native[1]) >= 17)


async def report_offline(account, client):
    lock = account.data.setdefault("ghost_status_lock", asyncio.Lock())
    with platform_errors():
        async with asyncio.timeout(3):
            async with lock:
                if not account.running or account.data.get("client") is not client:
                    raise rpc.Unavailable("The original Telegram connection is unavailable.")
                if not account.ghost or account.data.get("sign_out_retiring") is not None:
                    raise rpc.Cancelled("The offline status request was superseded.")
                if account.data.get("ghost_human_account") is not True:
                    raise rpc.NotSupported("Telegram offline status requires a signed-in user.")
                result = await client(functions.account.UpdateStatusRequest(offline=True))
                if result is not True:
                    raise rpc.Unavailable("Telegram did not acknowledge the offline status request.")
                if (not account.running or not account.ghost or account.data.get("client") is not client
                        or account.data.get("sign_out_retiring") is not None):
                    raise rpc.Cancelled("The offline status result was superseded.")


async def connect_offline(account, client):
    try:
        await report_offline(account, client)
    except rpc.PluginError:
        return False
    return True
