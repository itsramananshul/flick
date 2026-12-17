from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import ssl
import tempfile
import threading
import unittest
from unittest.mock import patch
from uuid import uuid4

import bridge


class RemoteTests(unittest.TestCase):
    def setUp(self):
        (Path(__file__).parent.parent / ".build").mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=Path(__file__).parent.parent / ".build")
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.path = self.folder / "fake.sock"
        self.path.touch()
        self.remote = bridge.Remote(self.path)
        self.id = str(uuid4())
        mock = patch("bridge.control")
        self.control = mock.start()
        self.addCleanup(mock.stop)
        self.control.return_value = dict(task_id=3, state="active", notes=["private"])

    def run_task(self):
        self.assertEqual(self.remote.request("run", self.id, text="Open Notes"), {"state": "active"})
        self.control.assert_called_once_with(self.path, op="run_task", text="Open Notes")

    def test_only_owned_task(self):
        self.run_task()
        with self.assertRaises(bridge.Unavailable):
            self.remote.request("status", str(uuid4()))
        self.remote.request("stop", str(uuid4()))
        self.control.assert_called_once()
        self.control.return_value = dict(state="done", notes=["ignored", "Finished"])
        self.assertEqual(self.remote.request("status", self.id), dict(state="done", message="Finished"))
        self.control.assert_called_with(self.path, op="task_status", id=3)

    def test_cancel_before_submission(self):
        self.remote.request("stop", self.id)
        with self.assertRaises(bridge.Unavailable):
            self.remote.request("run", self.id, "Too late")
        self.control.assert_not_called()

    def test_lost_phone_stops_active_task(self):
        self.run_task()
        self.control.side_effect = [dict(state="active"), dict(stopped=True)]
        self.remote.deadline = 0
        self.remote.expire()
        self.control.assert_called_with(self.path, op="stop")
        self.assertIsNone(self.remote.active)

    def test_restarted_brain_cannot_be_stopped(self):
        self.run_task()
        self.path.rename(self.folder / "old")
        self.path.touch()
        with self.assertRaises(bridge.Unavailable):
            self.remote.request("stop", self.id)
        self.control.assert_called_once()

    def test_refuse_arbitrary_control(self):
        for op in ("observe", "act", "set_mode", "tasks"):
            with self.assertRaises(ValueError):
                self.remote.request(op, self.id)
        self.control.assert_not_called()

    def test_https_boundary(self):
        with bridge.Server(("127.0.0.1", 0), bridge.Handler) as server:
            server.context, server.auth = bridge.configure(self.folder, "127.0.0.1", server.server_port)
            server.remote = self.remote
            context = ssl.create_default_context(cafile=str(self.folder / "cert.pem"))
            context.check_hostname = False  # private test CA with a generic subject
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                def send(headers):
                    with closing(http.client.HTTPSConnection("127.0.0.1", server.server_port, context=context)) as conn:
                        conn.request("POST", "/v1/remote", json.dumps(dict(op="run", id=self.id, text="Hello")), headers)
                        return conn.getresponse().status
                self.assertEqual(send({}), 403)
                self.control.assert_not_called()
                self.assertEqual(send({"Authorization": server.auth}), 200)
                self.control.assert_called_once()
            finally:
                server.shutdown()
                worker.join()


if __name__ == "__main__":
    os.umask(0o077)
    unittest.main()
