"""Runner regressions execute in Actions, without cancelling retained holders."""
import asyncio

import pytest

from native_case import run


def test_original_case_exception_survives_pending_cancellation_resistant_work():
    async def case():
        async def original():
            while True:
                try:
                    await asyncio.get_running_loop().create_future()
                except asyncio.CancelledError:
                    pass
        asyncio.create_task(original())
        await asyncio.sleep(0)
        raise ValueError("original native fixture failure")
    with pytest.raises(AssertionError, match="ValueError: original native fixture failure"):
        run(case())


def test_successful_lost_completion_case_exits_only_its_owned_process():
    async def case():
        async def original():
            while True:
                try:
                    await asyncio.get_running_loop().create_future()
                except asyncio.CancelledError:
                    pass
        task = asyncio.create_task(original())
        await asyncio.sleep(0)
        task.cancel()
        await asyncio.sleep(0)
        assert not task.done()
    run(case())


def test_watchdog_reports_pending_original_stack_without_waiting_for_cancellation():
    async def case():
        await asyncio.get_running_loop().create_future()
    with pytest.raises(AssertionError, match="watchdog expired.*actual settlement"):
        run(case(), timeout=0.1)
