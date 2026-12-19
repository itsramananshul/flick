"""Own one disposable browser until the page client's pipe closes."""

import subprocess
import sys
import tempfile


def main(command: list[str]) -> None:
    with tempfile.TemporaryDirectory(prefix="flick-page-", ignore_cleanup_errors=True) as profile:
        args = [command[0], f"--user-data-dir={profile}", *command[1:]]
        browser = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            print(profile, flush=True)
            sys.stdin.buffer.read()  # EOF also arrives when the client is killed
        finally:
            browser.terminate()
            try:
                browser.wait(timeout=10)
            except subprocess.TimeoutExpired:
                browser.kill()
                browser.wait()


if __name__ == "__main__":
    main(sys.argv[1:])
