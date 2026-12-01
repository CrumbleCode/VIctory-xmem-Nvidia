#!/usr/bin/env python3
"""Sums up a run of tools/route.sh, from its first key press to its end:
frames a second (by the play log's 5 s lines), the longest the card took over
the layer's binds, and how many submissions waited for them.

    tools/route_stats.py local/route/<run> [local/route/<run> ...]
"""
import os
import re
import sys
from statistics import mean


def times(folder):
    steps = open(f"{folder}/steps.txt").read().splitlines()
    first = next(l.split()[0] for l in steps if " keys " in l)
    last = next(l.split()[0] for l in steps if l.split()[1] == "end")
    return first, last


def summary(folder):
    start, end = times(folder)
    text = re.sub(r"\x1b\[[0-9;]*m", "", open(f"{folder}/play.log", errors="replace").read())
    fps, copies = [], []
    for m in re.finditer(r"T(\d\d:\d\d:\d\d)\.\d+Z\s+INFO stats: frame fps=([\d.]+).*?copy_ms=([\d.]+)", text):
        if start <= m.group(1) <= end:
            fps.append(float(m.group(2)))
            copies.append(float(m.group(3)))
    # the other build's frame line: "N fps, M ms/frame (P preparing: copies C ms ...; ... B copying back ...)"
    for m in re.finditer(r"T(\d\d:\d\d:\d\d)\.\d+Z\s+INFO \S+: ([\d.]+) fps, [\d.]+ ms/frame \([\d.]+ preparing: copies ([\d.]+) ms.*?; ([\d.]+) copying back", text):
        if start <= m.group(1) <= end:
            fps.append(float(m.group(2)))
            copies.append(float(m.group(3)) + float(m.group(4)))
    late, waited, submits, now = [], 0, 0, None
    prev = None
    for line in text.splitlines():
        m = re.search(r"memory at (\S+) UTC", line)
        if m:
            now = m.group(1)
            continue
        m = re.search(r"(\d+) of (\d+) submissions waited for binds not done.*binds done at most ([\d.]+) ms", line)
        if m and now:
            w, s = int(m.group(1)), int(m.group(2))
            if prev and start <= now <= end:
                waited += w - prev[0]
                submits += s - prev[1]
                late.append(float(m.group(3)))
            prev = (w, s)
    steps = open(f"{folder}/steps.txt").read()
    vram = [int(v) for v in re.findall(r"vram_mb=(\d+)", steps)]
    rss = [int(v) for v in re.findall(r"rss_mb=(\d+)", steps)]
    mem = f"; card memory in use {min(vram)}-{max(vram)} MB, resident {min(rss)}-{max(rss)} MB" if vram and rss else ""
    room = re.search(r"'no room' lines in the log: (\d+)", steps)
    mem += f"; 'no room' lines {room.group(1)}" if room else ""
    # the card's busy share of the frame (stats: clock busy_percent) and the
    # frame's length
    busy, frame_ms = [], []
    for m in re.finditer(r"T(\d\d:\d\d:\d\d)\.\d+Z\s+INFO stats: clock idle_ms=[\d.]+ busy_percent=([\d.]+)", text):
        if start <= m.group(1) <= end:
            busy.append(float(m.group(2)))
    for m in re.finditer(r"T(\d\d:\d\d:\d\d)\.\d+Z\s+INFO stats: frame fps=[\d.]+ frame_ms=([\d.]+)", text):
        if start <= m.group(1) <= end:
            frame_ms.append(float(m.group(2)))
    if copies:
        mem += f"; copies to and from the card {mean(copies):.1f} ms a frame"
    if busy and frame_ms:
        mem += f"; card busy {mean(busy):.0f}% of {mean(frame_ms):.1f} ms frames = {mean(busy) * mean(frame_ms) / 100:.1f} ms a frame"
    if not fps:
        return f"{folder}: no frame lines between {start} and {end}"
    return (f"{folder}: {start}-{end}, fps mean {mean(fps):.1f}, worst {min(fps):.1f}, "
            f"below 8: {sum(f < 8 for f in fps)} of {len(fps)}; binds done at most {max(late, default=0):.0f} ms after sending "
            f"(median of the 10 s maxima {sorted(late)[len(late) // 2] if late else 0:.0f}); "
            f"submissions that waited for binds {waited} of {submits}{mem}")




def threads(folder, frames_per_s):
    """Processor time per thread name over the run, ms a frame."""
    def read(name):
        out = {}
        try:
            for line in open(f"{folder}/{name}"):
                t, n, thread = line.split(maxsplit=2)
                out[thread.strip()] = (int(t), int(n))
        except OSError:
            return None
        return out
    a, b = read("threads-start.txt"), read("threads-end.txt")
    if not a or not b:
        return None
    start, end = times(folder)
    import datetime
    secs = (datetime.datetime.strptime(end, "%H:%M:%S") - datetime.datetime.strptime(start, "%H:%M:%S")).seconds
    frames = frames_per_s * secs
    tick = os.sysconf("SC_CLK_TCK")
    rows = sorted(((b[k][0] - a.get(k, (0, 0))[0]) / tick * 1000 / frames, k, b[k][1]) for k in b)
    return rows[::-1][:12], sum(r[0] for r in rows)


for folder in sys.argv[1:]:
    folder = folder.rstrip("/")
    line = summary(folder)
    print(line)
    m = re.search(r"fps mean ([\d.]+)", line)
    t = m and threads(folder, float(m.group(1)))
    if t:
        rows, total = t
        print(f"  processor, ms a frame by thread name ({total:.0f} in all): " +
              ", ".join(f"{name} {ms:.1f} ({n})" for ms, name, n in rows))
