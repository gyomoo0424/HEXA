"""Runs only inside the preconfigured Linux container. No host interpreter is used."""
import base64
import json
import os
import stat
import sys

FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
DIR = FLAGS | os.O_DIRECTORY
req = json.load(sys.stdin)
path = req["path"]
parts = path.split("/") if path else []
if any(part in ("", ".", "..") for part in parts):
    raise ValueError("invalid relative path")
if req["op"] in ("write", "mkdir") and (not parts or parts[0].lower() == "inputs"):
    raise ValueError("read-only inputs")

def parent(parts, create=False):
    fd = os.open("/work", DIR)
    for name in parts:
        if create:
            try:
                os.mkdir(name, dir_fd=fd)
            except FileExistsError:
                pass
        nxt = os.open(name, DIR, dir_fd=fd)
        os.close(fd)
        fd = nxt
    return fd

def listing(fd, prefix, result, count):
    count[0] += 1
    if count[0] > 4096:
        raise ValueError("entry limit")
    info = os.fstat(fd)
    if stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
        result.append(prefix)
    elif stat.S_ISDIR(info.st_mode):
        for name in os.listdir(fd):
            child = os.open(name, FLAGS, dir_fd=fd)
            try:
                listing(child, prefix + "/" + name if prefix else name, result, count)
            finally:
                os.close(child)
    else:
        raise ValueError("special file or linked file")

op = req["op"]
if op == "mkdir":
    os.close(parent(parts, True))
    result = True
elif op == "write":
    directory = parent(parts[:-1], True)
    fd = os.open(parts[-1], os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600, dir_fd=directory)
    with os.fdopen(fd, "wb") as stream:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError("invalid output")
        stream.truncate(0)
        stream.write(base64.b64decode(req["data"], validate=True))
    result = True
else:
    directory = parent(parts[:-1])
    fd = os.open(parts[-1], FLAGS, dir_fd=directory) if parts else directory
    if op == "list":
        result = []
        listing(fd, path, result, [0])
        result.sort()
    elif op == "read":
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > req["cap"]:
            raise ValueError("unreadable, linked or oversized file")
        with os.fdopen(fd, "rb") as stream:
            data = stream.read(req["cap"] + 1)
        if len(data) > req["cap"]:
            raise ValueError("file exceeded limit")
        result = base64.b64encode(data).decode("ascii")
    else:
        raise ValueError("unknown operation")
json.dump(result, sys.stdout, ensure_ascii=True)
