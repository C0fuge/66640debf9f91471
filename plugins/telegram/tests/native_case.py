"""Bounded offline native cases; retained original work ends at child exit.

Do not cancel production holders to make a failed test finish. Their cancellation
resistance is part of the contract exercised by these cases.
"""
import asyncio
import multiprocessing
import os
import traceback

_diagnostics = []


def register_diagnostics(callback):
    _diagnostics.append(callback)


def run(coro, *, timeout=12):
    receive, send = multiprocessing.get_context("fork").Pipe(duplex=False)

    def isolated():
        receive.close()
        loop = asyncio.new_event_loop()
        asyncio.set_event_loop(loop)

        def finish(error):
            details = [error]
            if error is not None:
                for callback in _diagnostics:
                    try:
                        details.append(callback())
                    except Exception:
                        details.append(traceback.format_exc())
                # Stack locations only: never serialize arbitrary task locals.
                for task in list(asyncio.all_tasks(loop))[:16]:
                    coro = task.get_coro()
                    details.append("Pending " + getattr(coro, "__qualname__", type(coro).__name__))
                    for frame in task.get_stack(limit=3):
                        details.extend(traceback.format_stack(frame, limit=1))
            send.send(None if error is None else "\n".join(details))
            send.close()
            # asyncio.run teardown would wait forever on deliberately retained
            # original completion channels. Only this owned child is exited.
            os._exit(0 if error is None else 1)

        loop.call_later(timeout, finish, "Native case watchdog expired before actual settlement")
        try:
            loop.run_until_complete(coro)
        except BaseException:
            finish(traceback.format_exc())
        else:
            finish(None)

    process = multiprocessing.get_context("fork").Process(target=isolated)
    try:
        process.start()
        send.close()
        assert receive.poll(timeout + 2), "Native child exceeded its independent watchdog"
        try:
            error = receive.recv()
        except EOFError:
            raise AssertionError("Native child exited without a case result") from None
        process.join(1)
        assert error is None, error
        assert process.exitcode == 0, f"Native child exit status: {process.exitcode}"
    finally:
        if process.pid is not None and process.is_alive():
            process.terminate()
            process.join(1)
            if process.is_alive():
                process.kill()
                process.join(1)
        coro.close()
        receive.close()
        send.close()
