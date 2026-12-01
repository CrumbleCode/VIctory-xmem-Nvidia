#!/usr/bin/env python3
"""The game's processor time so far, by thread name: one line per name,
`<ticks> <threads> <name>`, ticks being user plus system time in clock ticks
(os.sysconf('SC_CLK_TCK') a second). The game is the process named `main`
with the most resident memory (Wine names its threads after the title's).

    tools/threads.py > threads.txt
"""
import collections
import os
import sys


def game():
    best = None
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            with open(f"/proc/{pid}/comm") as f:
                if f.read().strip() != "main":
                    continue
            with open(f"/proc/{pid}/statm") as f:
                rss = int(f.read().split()[1])
        except OSError:
            continue
        if best is None or rss > best[1]:
            best = (pid, rss)
    return best and best[0]


pid = game()
if not pid:
    sys.exit("no game running")
ticks = collections.Counter()
threads = collections.Counter()
for tid in os.listdir(f"/proc/{pid}/task"):
    try:
        with open(f"/proc/{pid}/task/{tid}/stat") as f:
            stat = f.read()
    except OSError:
        continue
    name = stat[stat.index("(") + 1 : stat.rindex(")")]
    fields = stat[stat.rindex(")") + 2 :].split()
    ticks[name] += int(fields[11]) + int(fields[12])  # utime, stime
    threads[name] += 1
for name, t in ticks.most_common():
    print(t, threads[name], name)
