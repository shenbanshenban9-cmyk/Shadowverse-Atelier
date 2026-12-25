"""Bridge for the Rust Windows resource updater used by the existing desktop host."""
import atexit
import json
import os
import subprocess
import threading

from rust_service import _exe


class Updates:
    def __init__(self, root):
        self.root = root
        self.lock = threading.RLock()
        self.process = None
        self.active = {}
        atexit.register(self.close)
        try:
            self.action({"action":"status"})
        except (ValueError,OSError):
            pass

    def close(self):
        with self.lock:
            process, self.process = self.process, None
            if process is None:
                return
            process.stdin.close()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            process.stdout.close()

    def action(self, request):
        with self.lock:
            if self.process is None or self.process.poll() is not None:
                self.close()
                self.process = subprocess.Popen(
                    [str(_exe), '--updates', str(self.root)],
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    creationflags=subprocess.CREATE_NO_WINDOW if os.name=='nt' else 0,
                )
            try:
                self.process.stdin.write(json.dumps(request, ensure_ascii=False).encode('utf8')+b'\n')
                self.process.stdin.flush()
                result = json.loads(self.process.stdout.readline())
            except (ValueError, OSError):
                self.close()
                raise OSError('资源更新服务没有返回有效响应') from None
            if 'error' in result:
                raise ValueError(result['error'])
            self.active = result['active']
            return result['status']

    def check_auto(self):
        def run():
            try:
                self.action({'action':'check-auto'})
            except (ValueError, OSError):
                pass
        threading.Thread(target=run, daemon=True).start()
