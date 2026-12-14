"""Print the target child's Darwin rusage independently of /usr/bin/time -l."""
import os
import sys

command = sys.argv[1:]
pid = os.posix_spawn(command[0], command, os.environ)
_, status, usage = os.wait4(pid, 0)
exit_code = os.waitstatus_to_exitcode(status)
print(f"child_exit={exit_code} peak_rss_bytes={usage.ru_maxrss}", flush=True)
sys.exit(exit_code)
