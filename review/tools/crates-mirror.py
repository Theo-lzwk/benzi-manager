"""crates.io 本地只读镜像（Claude 的调度工具，Codex 不得修改）。

原因：Codex 的 Windows 沙箱账户无法建立 Schannel TLS 连接（SEC_E_NO_CREDENTIALS），
沙箱内的 cargo 访问不了 https://index.crates.io。本脚本在沙箱外以当前用户运行，
在 127.0.0.1 上用普通 HTTP 转发 crates.io 的 sparse 索引和 .crate 下载；
沙箱内的 cargo 通过 source replacement 指向它。cargo 仍会用索引里的 SHA-256 校验每个 .crate，
Cargo.lock 里记录的仍是标准的 crates.io 源。

用法：python crates-mirror.py <端口> <缓存目录>
"""

import http.server
import json
import os
import re
import sys
import urllib.error
import urllib.request

PORT = int(sys.argv[1])
CACHE = sys.argv[2]
INDEX = "https://index.crates.io/"
STATIC = "https://static.crates.io/crates/{0}/{0}-{1}.crate"
DL_RE = re.compile(r"^/dl/([A-Za-z0-9_-]+)/([A-Za-z0-9.+_-]+)/download$")
INDEX_RE = re.compile(r"^/[A-Za-z0-9/_-]+$")


def fetch(url):
    req = urllib.request.Request(url, headers={"User-Agent": "benzi-crates-mirror"})
    with urllib.request.urlopen(req, timeout=60) as resp:
        return resp.read()


class Handler(http.server.BaseHTTPRequestHandler):
    def send_bytes(self, code, body, ctype="application/octet-stream"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):  # noqa: N802
        path = self.path.split("?", 1)[0]
        try:
            if path == "/config.json":
                cfg = {"dl": f"http://127.0.0.1:{PORT}/dl/{{crate}}/{{version}}/download", "api": None}
                return self.send_bytes(200, json.dumps(cfg).encode(), "application/json")
            m = DL_RE.match(path)
            if m:
                name, ver = m.group(1).lower(), m.group(2)
                local = os.path.join(CACHE, "crates", f"{name}-{ver}.crate")
                if not os.path.exists(local):
                    data = fetch(STATIC.format(name, ver))
                    os.makedirs(os.path.dirname(local), exist_ok=True)
                    tmp = local + ".part"
                    with open(tmp, "wb") as f:
                        f.write(data)
                    os.replace(tmp, local)
                with open(local, "rb") as f:
                    return self.send_bytes(200, f.read())
            if INDEX_RE.match(path) and ".." not in path:
                return self.send_bytes(200, fetch(INDEX + path.lstrip("/").lower()), "text/plain")
            return self.send_bytes(404, b"not found", "text/plain")
        except urllib.error.HTTPError as e:
            return self.send_bytes(e.code if e.code in (404, 410, 451) else 502, str(e).encode(), "text/plain")
        except Exception as e:  # noqa: BLE001
            return self.send_bytes(502, str(e).encode(), "text/plain")

    def log_message(self, fmt, *args):
        sys.stderr.write("%s\n" % (fmt % args))


if __name__ == "__main__":
    os.makedirs(CACHE, exist_ok=True)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    print(f"crates-mirror listening on 127.0.0.1:{PORT}", flush=True)
    srv.serve_forever()
