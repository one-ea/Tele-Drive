import asyncio
import ctypes
import os
import json
import pathlib
import sys
import tempfile
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "scripts/verify-network-interruption.py"


FAKE_CLIENT = r'''import asyncio, json, os, pathlib, sys, time
receipt = pathlib.Path(sys.argv[1])
port = int(sys.argv[2])
mutate = sys.argv[3] == "mutate"
pathlib.Path(sys.argv[4]).write_text(str(os.getpid()))
operation = "a" * 64
child_operation = "b" * 64
main = {"operation_id": operation, "status": "uploading", "manifest_message_id": None,
        "manifest": {"file_size": 3, "file_sha256": "c" * 64, "parts": [
          {"ordinal": 0, "state": "confirmed", "message_id": "101"},
          {"ordinal": 1, "state": "sending", "message_id": None},
          {"ordinal": 2, "state": "pending", "message_id": None}]}}
part = {"operation_id": child_operation, "status": "pending", "temporary_message_id": "202"}
child = pathlib.Path(str(receipt) + ".part-000001.json")
receipt.write_text(json.dumps(main))
child.write_text(json.dumps(part))
if sys.argv[3] == "hang":
    while True:
        time.sleep(1)

async def change_identity_after_disconnect():
    await asyncio.sleep(0.3)
    main["operation_id"] = "d" * 64
    receipt.write_text(json.dumps(main))
    await asyncio.sleep(3)

async def run():
    if mutate:
        asyncio.create_task(change_identity_after_disconnect())
    offset = 0
    while offset < 131072:
        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            while offset < 131072:
                writer.write(bytes([offset % 251]) * 4096)
                await writer.drain()
                response = await reader.read(4096)
                if not response:
                    raise ConnectionError("proxy closed")
                offset += len(response)
            writer.close()
            await writer.wait_closed()
        except (ConnectionError, OSError):
            await asyncio.sleep(0.02)
    main["status"] = "uploaded"
    main["manifest_message_id"] = "303"
    main["manifest_sha256"] = "e" * 64
    main["manifest"]["parts"][1].update({"state": "confirmed", "message_id": "202"})
    main["manifest"]["parts"][2].update({"state": "confirmed", "message_id": "203"})
    receipt.write_text(json.dumps(main))
    child.write_text(json.dumps({"operation_id": child_operation, "status": "uploaded", "message_id": "202"}))

asyncio.run(run())
'''


class NetworkInterruptionVerifierTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.directory = pathlib.Path(self.temporary.name)
        self.receipt = self.directory / "receipt.json"
        self.evidence = self.directory / "evidence.json"
        self.child_pid = self.directory / "child.pid"

    def tearDown(self):
        self.temporary.cleanup()

    def run_verifier(self, mode):
        async def echo(reader, writer):
            try:
                while data := await reader.read(16384):
                    writer.write(data)
                    await writer.drain()
            finally:
                writer.close()
                await writer.wait_closed()

        async def execute():
            server = await asyncio.start_server(echo, "127.0.0.1", 0)
            upstream = server.sockets[0].getsockname()[1]
            client = self.directory / "client.py"
            client.write_text(FAKE_CLIENT, encoding="utf-8")
            timeout = "1" if mode == "hang" else "8"
            command = [sys.executable, str(VERIFIER), "--receipt", str(self.receipt),
                       "--evidence", str(self.evidence), "--part", "1",
                       "--upstream-port", str(upstream), "--outage-seconds", "0.5",
                       "--bytes-before-cut", "16384", "--upload-rate", "262144",
                       "--timeout", timeout, "--", sys.executable, str(client),
                       str(self.receipt), "{proxy_port}", mode, str(self.child_pid)]
            result = await asyncio.create_subprocess_exec(
                *command, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
            try:
                stdout, stderr = await asyncio.wait_for(result.communicate(), timeout=10)
            finally:
                server.close()
                await server.wait_closed()
            return result.returncode, stdout.decode(errors="replace"), stderr.decode(errors="replace")

        return asyncio.run(execute())

    def test_reconnects_and_preserves_durable_references(self):
        return_code, stdout, stderr = self.run_verifier("normal")
        self.assertEqual(return_code, 0, msg=stdout + stderr)
        evidence = json.loads(self.evidence.read_text())
        self.assertTrue(evidence["passed"])
        self.assertTrue(evidence["process_alive_during_outage"])
        self.assertTrue(evidence["confirmed_references_preserved"])
        self.assertGreater(evidence["traffic"]["rejected_during_outage"], 0)

    def test_rejects_operation_identity_change_during_outage(self):
        return_code, stdout, stderr = self.run_verifier("mutate")
        self.assertNotEqual(return_code, 0, msg=stdout + stderr)
        self.assertTrue(self.evidence.exists(), msg=stdout + stderr)
        evidence = json.loads(self.evidence.read_text())
        self.assertFalse(evidence["passed"])
        self.assertTrue(evidence["outage_injected"])
        self.assertFalse(evidence["operation_unchanged_during_outage"])
        self.assertEqual(evidence["error_type"], "RuntimeError", msg=stdout + stderr)

    def test_timeout_cleans_up_child_and_writes_evidence(self):
        return_code, stdout, stderr = self.run_verifier("hang")
        self.assertNotEqual(return_code, 0, msg=stdout + stderr)
        evidence = json.loads(self.evidence.read_text())
        self.assertFalse(evidence["passed"])
        self.assertEqual(evidence["error_type"], "TimeoutError", msg=stdout + stderr)
        self.assertFalse(evidence["outage_injected"])
        child_pid = int(self.child_pid.read_text())
        if os.name == "nt":
            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_uint32]
            kernel32.OpenProcess.restype = ctypes.c_void_p
            handle = kernel32.OpenProcess(0x1000, 0, child_pid)
            if handle:
                try:
                    exit_code = ctypes.c_uint32()
                    kernel32.GetExitCodeProcess.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_uint32)]
                    kernel32.GetExitCodeProcess.restype = ctypes.c_int
                    self.assertTrue(kernel32.GetExitCodeProcess(handle, ctypes.byref(exit_code)))
                    self.assertNotEqual(exit_code.value, 259, "Timed-out child process is still running")
                finally:
                    kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
                    kernel32.CloseHandle(handle)
            else:
                error = ctypes.get_last_error()
                self.assertEqual(error, 87, f"Could not verify child process state, WinError {error}")
        else:
            with self.assertRaises(ProcessLookupError):
                os.kill(child_pid, 0)


if __name__ == "__main__":
    unittest.main()
