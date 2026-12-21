"""Run a transfer through a loopback TCP relay and interrupt only that relay.

Requires Python 3.11 or newer. The command after -- must accept a proxy port,
written as {proxy_port}. No traffic bodies or authentication values are logged.
"""

import argparse
import asyncio
import contextlib
import hashlib
import json
import math
import os
import pathlib
import signal
import time


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None
    except (OSError, ValueError):
        return None


async def stop_process_tree(process):
    if process.returncode is not None:
        return
    if os.name == "nt":
        cleanup = await asyncio.create_subprocess_exec(
            "taskkill.exe", "/PID", str(process.pid), "/T", "/F",
            stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL)
        await cleanup.wait()
    else:
        with contextlib.suppress(ProcessLookupError):
            os.killpg(process.pid, signal.SIGKILL)
    await process.wait()


def confirmed_ids(receipt):
    return {part["ordinal"]: part.get("message_id")
            for part in receipt["manifest"]["parts"] if part["state"] == "confirmed"}


async def verify(args):
    receipt_path = pathlib.Path(args.receipt)
    child_path = pathlib.Path(str(receipt_path) + f".part-{args.part:06d}.json")
    if receipt_path.exists() or child_path.exists():
        raise ValueError("Use a new receipt path for a new interruption experiment")
    if pathlib.Path(args.evidence).exists():
        raise ValueError("Use a new evidence path to preserve earlier results")
    if not args.command or not any("{proxy_port}" in value for value in args.command):
        raise ValueError("Supply a command containing {proxy_port} after --")
    started = time.monotonic()
    online = True
    writers = set()
    workers = set()
    traffic = {"upstream_bytes": 0, "downstream_bytes": 0, "connections": 0,
               "rejected_during_outage": 0}

    async def copy(source, target, counter):
        while data := await source.read(16384):
            target.write(data)
            await target.drain()
            traffic[counter] += len(data)
            if counter == "upstream_bytes" and args.upload_rate:
                await asyncio.sleep(len(data) / args.upload_rate)

    async def connection(reader, writer):
        task = asyncio.current_task()
        workers.add(task)
        writers.add(writer)
        upstream = None
        pumps = []
        try:
            if not online:
                traffic["rejected_during_outage"] += 1
                return
            upstream_reader, upstream = await asyncio.wait_for(
                asyncio.open_connection("127.0.0.1", args.upstream_port), 5)
            writers.add(upstream)
            if not online:
                return
            traffic["connections"] += 1
            pumps = [asyncio.create_task(copy(reader, upstream, "upstream_bytes")),
                     asyncio.create_task(copy(upstream_reader, writer, "downstream_bytes"))]
            await asyncio.wait(pumps, return_when=asyncio.FIRST_COMPLETED)
        except (ConnectionError, OSError, TimeoutError):
            pass
        finally:
            for pump in pumps:
                pump.cancel()
            await asyncio.gather(*pumps, return_exceptions=True)
            for stream in (writer, upstream):
                if stream:
                    writers.discard(stream)
                    stream.close()
                    with contextlib.suppress(ConnectionError, OSError):
                        await stream.wait_closed()
            workers.discard(task)

    server = await asyncio.start_server(connection, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    command = [value.replace("{proxy_port}", str(port)) for value in args.command]
    process = None
    completion = None
    evidence = {"passed": False, "outage_seconds_requested": args.outage_seconds,
                "part": args.part, "upstream_port": args.upstream_port}
    outage_injected = False
    failure = None
    try:
        process = await asyncio.create_subprocess_exec(
            *command, **({"start_new_session": True} if os.name != "nt" else {}))
        completion = asyncio.create_task(process.wait())
        async with asyncio.timeout(args.timeout):
            pending_bytes = None
            while not completion.done():
                child = read_json(child_path)
                if child and child.get("status") == "pending" and child.get("temporary_message_id"):
                    if pending_bytes is None:
                        pending_bytes = traffic["upstream_bytes"]
                    if traffic["upstream_bytes"] - pending_bytes >= args.bytes_before_cut:
                        break
                await asyncio.sleep(.02)
            else:
                raise RuntimeError("Transfer ended before interruption could be injected")
            before = read_json(receipt_path)
            child_before = read_json(child_path)
            if (not before or args.part >= len(before["manifest"]["parts"])
                    or not child_before or child_before.get("status") != "pending"
                    or before["manifest"]["parts"][args.part]["state"] != "sending"):
                raise RuntimeError("Durable receipt missing before outage")
            confirmed_before = confirmed_ids(before)
            if sorted(confirmed_before) != list(range(args.part)):
                raise RuntimeError("Expected previous parts to be confirmed before outage")
            expected_states = ["confirmed"] * args.part + ["sending"] + [
                "pending"] * (len(before["manifest"]["parts"]) - args.part - 1)
            if [part["state"] for part in before["manifest"]["parts"]] != expected_states:
                raise RuntimeError("Unexpected multipart progress before outage")
            forwarded_before_cut = traffic["upstream_bytes"] - pending_bytes
            online = False
            outage_injected = True
            outage_started = time.monotonic()
            for writer in list(writers):
                writer.transport.abort()
            print("test_proxy_disconnected", flush=True)
            await asyncio.sleep(args.outage_seconds)
            during = read_json(receipt_path)
            child_during = read_json(child_path)
            alive_during = not completion.done()
            outage_duration = time.monotonic() - outage_started
            online = True
            print("test_proxy_restored", flush=True)
            evidence.update({
                "actual_outage_seconds": outage_duration,
                "process_alive_during_outage": alive_during,
                "operation_unchanged_during_outage": bool(during and before["operation_id"] == during["operation_id"]),
                "part_operation_unchanged_during_outage": bool(child_during and child_before["operation_id"] == child_during["operation_id"]),
                "confirmed_parts_before_outage": len(confirmed_before),
                "confirmed_parts_during_outage": len(confirmed_ids(during)) if during else None,
                "bytes_forwarded_after_pending_before_cut": forwarded_before_cut,
                "part_pending_during_outage": bool(child_during and child_during.get("status") == "pending"),
                "manifest_absent_during_outage": bool(during and not during.get("manifest_message_id")),
                "part_states_during_outage": [part["state"] for part in during["manifest"]["parts"]] if during else None,
            })
            if (not alive_during
                    or not evidence["operation_unchanged_during_outage"]
                    or not evidence["part_operation_unchanged_during_outage"]
                    or not evidence["part_pending_during_outage"]
                    or not evidence["manifest_absent_during_outage"]
                    or evidence["part_states_during_outage"] != expected_states
                    or confirmed_ids(during) != confirmed_before
                    or outage_duration < args.outage_seconds
                    or traffic["rejected_during_outage"] == 0):
                raise RuntimeError("Receipt continuity or incomplete-outage check failed")
            exit_code = await asyncio.shield(completion)
            after = read_json(receipt_path)
            if exit_code != 0 or not after or after.get("status") != "uploaded":
                raise RuntimeError("Transfer did not complete after reconnect")
            if not alive_during or after["operation_id"] != before["operation_id"]:
                raise RuntimeError("Process or operation continuity check failed")
            final_ids = confirmed_ids(after)
            if any(final_ids.get(ordinal) != identifier for ordinal, identifier in confirmed_before.items()):
                raise RuntimeError("A confirmed part changed its message reference")
            child_after = read_json(child_path)
            if (not after.get("manifest_message_id") or not after.get("manifest_sha256")
                    or len(final_ids) != len(after["manifest"]["parts"])
                    or not all(final_ids.values()) or not child_after
                    or child_after.get("status") != "uploaded"
                    or child_after.get("operation_id") != child_before["operation_id"]
                    or child_after.get("message_id") != final_ids.get(args.part)
                    or before["manifest"]["file_sha256"] != after["manifest"]["file_sha256"]
                    or before["manifest"]["file_size"] != after["manifest"]["file_size"]):
                raise RuntimeError("Final manifest or part continuity check failed")
            evidence.update({"passed": True, "status": after["status"],
                "file_size": after["manifest"]["file_size"], "file_sha256": after["manifest"]["file_sha256"],
                "parts": len(after["manifest"]["parts"]), "confirmed_references_preserved": True,
                "manifest_published": bool(after.get("manifest_message_id")),
                "receipt_sha256": hashlib.sha256(receipt_path.read_bytes()).hexdigest()})
    except (Exception, asyncio.CancelledError) as error:
        evidence["error_type"] = type(error).__name__
        failure = error
    finally:
        online = True
        if process and process.returncode is None:
            with contextlib.suppress(OSError, ProcessLookupError):
                await stop_process_tree(process)
        if completion:
            with contextlib.suppress(asyncio.CancelledError):
                await asyncio.shield(completion)
        server.close()
        await server.wait_closed()
        for worker in list(workers):
            worker.cancel()
        await asyncio.gather(*list(workers), return_exceptions=True)
        evidence.update({"outage_injected": outage_injected, "traffic": traffic,
                         "elapsed_seconds": time.monotonic() - started})
        pathlib.Path(args.evidence).write_text(json.dumps(evidence, indent=2), encoding="utf-8")
        print(json.dumps(evidence), flush=True)
    if failure:
        raise failure


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--receipt", required=True)
    parser.add_argument("--evidence", required=True)
    parser.add_argument("--part", type=int, default=1)
    parser.add_argument("--upstream-port", type=int, default=7897)
    parser.add_argument("--outage-seconds", type=float, default=15)
    parser.add_argument("--bytes-before-cut", type=int, default=262144)
    parser.add_argument("--upload-rate", type=int, default=524288,
                        help="Per-connection upstream bytes/second, 0 disables throttling")
    parser.add_argument("--timeout", type=float, default=580)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.command[:1] == ["--"]:
        args.command.pop(0)
    if (args.part < 0 or not math.isfinite(args.outage_seconds) or args.outage_seconds <= 0
            or not math.isfinite(args.timeout) or args.timeout <= args.outage_seconds
            or args.upload_rate < 0 or args.bytes_before_cut < 1
            or not 1 <= args.upstream_port <= 65535):
        parser.error("Invalid interruption parameters")
    asyncio.run(verify(args))


if __name__ == "__main__":
    main()
