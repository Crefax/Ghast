#!/usr/bin/env python3
"""Minimal SOCKS5 proxy (RFC 1928 CONNECT + RFC 1929 username/password) for lab runs, on
127.0.0.1 only. Logs every greeting, auth result, CONNECT target (ipv4 / domain) and the byte
counts to stdout, so a run shows that the bot really went through it.
usage: socks5-proxy.py <port> <user> <pass>"""
import asyncio, struct, sys

PORT, USER, PASS = int(sys.argv[1]), sys.argv[2].encode(), sys.argv[3].encode()


def log(*a):
    print(*a, flush=True)


async def pipe(r, w, counter, key):
    try:
        while True:
            b = await r.read(65536)
            if not b:
                break
            counter[key] += len(b)
            w.write(b)
            await w.drain()
    except Exception:
        pass
    finally:
        try:
            w.close()
        except Exception:
            pass


async def handle(r, w):
    peer = w.get_extra_info("peername")
    try:
        ver, n = await r.readexactly(2)
        methods = await r.readexactly(n)
        log(f"greeting from {peer}: ver {ver} methods {list(methods)}")
        if ver != 5 or 2 not in methods:
            w.write(b"\x05\xff"); await w.drain(); w.close(); return
        w.write(b"\x05\x02"); await w.drain()
        av, ul = await r.readexactly(2)
        u = await r.readexactly(ul)
        (pl,) = await r.readexactly(1)
        p = await r.readexactly(pl)
        ok = av == 1 and u == USER and p == PASS
        log(f"auth user={u.decode(errors='replace')} ok={ok}")
        w.write(b"\x01" + (b"\x00" if ok else b"\x01")); await w.drain()
        if not ok:
            w.close(); return
        ver, cmd, _, atyp = await r.readexactly(4)
        if atyp == 1:
            host = ".".join(str(x) for x in await r.readexactly(4)); kind = "ipv4"
        elif atyp == 3:
            (ln,) = await r.readexactly(1); host = (await r.readexactly(ln)).decode(); kind = "domain"
        elif atyp == 4:
            host = (await r.readexactly(16)).hex(); kind = "ipv6"
        else:
            w.close(); return
        (port,) = struct.unpack(">H", await r.readexactly(2))
        log(f"CONNECT cmd={cmd} {kind} {host}:{port}")
        if cmd != 1:
            w.write(b"\x05\x07\x00\x01" + bytes(6)); await w.drain(); w.close(); return
        try:
            ur, uw = await asyncio.open_connection(host, port)
        except Exception as e:
            log(f"upstream failed: {e}")
            w.write(b"\x05\x05\x00\x01" + bytes(6)); await w.drain(); w.close(); return
        w.write(b"\x05\x00\x00\x01" + bytes(4) + struct.pack(">H", 0)); await w.drain()
        c = {"up": 0, "down": 0}
        await asyncio.gather(pipe(r, uw, c, "up"), pipe(ur, w, c, "down"))
        log(f"closed {host}:{port} up={c['up']} down={c['down']}")
    except asyncio.IncompleteReadError:
        log(f"short read from {peer}")


async def main():
    srv = await asyncio.start_server(handle, "127.0.0.1", PORT)
    log(f"listening 127.0.0.1:{PORT}")
    async with srv:
        await srv.serve_forever()


asyncio.run(main())
