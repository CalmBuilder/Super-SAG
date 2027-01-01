"""Loopback fixtures for enterprise-delegation-e2e.py. No real accounts or external I/O."""

import base64
import hashlib
import json
import secrets
import threading
import time
from collections import Counter
from html import escape
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import ProxyHandler, Request, build_opener

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import padding, rsa


def b64(data):
    return base64.urlsafe_b64encode(data).decode().rstrip("=")


def challenge(value):
    return b64(hashlib.sha256(value.encode()).digest())


def random_value():
    return secrets.token_urlsafe(36)


def http(url, body=None):
    data = None if body is None else json.dumps(body).encode()
    with build_opener(ProxyHandler({})).open(
        Request(url, data=data, headers={"Content-Type": "application/json"}), timeout=12
    ) as response:
        return json.load(response)


class AccessRefused(Exception):
    """Only an expected policy response may be counted as a denial."""


def fixture(stack, handler):
    class Mock(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass  # never log codes, cookies or bearer tokens

        def dispatch(self):
            url = urlsplit(self.path)
            try:
                data = self.rfile.read(int(self.headers.get("content-length", "0")))
                fields = parse_qs(url.query)
                assert all(len(v) == 1 for v in fields.values())
                response = handler(self, url.path, {k: v[0] for k, v in fields.items()}, data)
                status, headers, result = response if isinstance(response, tuple) else (200, {}, response)
            except AccessRefused as exc:
                status, headers, result = 403, {}, {"denied": str(exc)}
            except Exception:  # noqa: BLE001 - sanitize fixture failures at the HTTP boundary
                status, headers, result = 500, {}, {"fixture_error": True}
            self.send_response(status)
            for key, value in headers.items():
                self.send_header(key, value)
            page = isinstance(result, bytes)
            self.send_header("Content-Type", "text/html; charset=utf-8" if page else "application/json")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.end_headers()
            self.wfile.write(result if page else json.dumps(result).encode())

        do_GET = do_POST = dispatch

    server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Mock))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    return "http://localhost:" + str(server.server_port)


class Services:
    def __init__(self, stack, sag):
        self.count = Counter()
        self.issuer = fixture(stack, self.identity)
        self.business = fixture(stack, self.application)
        self.target = {"url": fixture(stack, self.model) + "/extract", "proxy": "direct", "model": "mock"}
        self.secret = random_value()
        self.callback = sag + "/enterprise/auth/oidc/callback"
        self.config = {
            "issuer": self.issuer,
            "authorization": self.issuer + "/authorize",
            "token": self.issuer + "/token",
            "jwks": self.issuer + "/jwks",
            "client_id": "sag",
            "client_secret": self.secret,
        }
        self.private = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        self.codes = {}
        self.fault = ""
        self.subject = "staff-1"
        self.signing = threading.Event()
        self.sign = threading.Event()
        self.sign.set()
        self.sessions = {}
        self.grants = {}
        self.paused = threading.Event()
        self.resume = threading.Event()
        self.resume.set()
        self.saved = []
        self.session = random_value()

    def identity(self, request, path, fields, data):
        self.count["idp" + path] += 1
        if path == "/jwks":
            key = self.private.public_key().public_numbers()
            keys = {
                "keys": [
                    {
                        "kid": "fixture",
                        "kty": "RSA",
                        "use": "sig",
                        "alg": "RS256",
                        "n": b64(key.n.to_bytes(256, "big")),
                        "e": "AQAB",
                    }
                ]
            }
            if self.fault == "jwks-multiple":
                keys["keys"] *= 2
            elif self.fault == "key-usage":
                keys["keys"][0]["key_ops"] = ["encrypt"]
            return keys
        if path == "/authorize":
            assert fields["redirect_uri"] == self.callback and fields["client_id"] == "sag"
            assert fields["response_type"] == "code" and fields["code_challenge_method"] == "S256"
            code = random_value()
            self.codes[code] = fields
            location = self.callback + "?" + urlencode({"state": fields["state"], "code": code})
            return 303, {"Location": location}, {}
        assert path == "/token"
        if self.fault == "offline":
            return 503, {}, {}
        self.signing.set()
        assert self.sign.wait(7)
        body = {k: v[0] for k, v in parse_qs(data.decode()).items()}
        item = self.codes.pop(body["code"])
        assert body["client_id"] == "sag" and body["client_secret"] == self.secret
        assert body["redirect_uri"] == self.callback and body["grant_type"] == "authorization_code"
        assert challenge(body["code_verifier"]) == item["code_challenge"]
        now = int(time.time())
        claims = {
            "iss": self.issuer,
            "aud": "sag",
            "sub": self.subject,
            "azp": "sag",
            "email": "demo@example.invalid",
            "iat": now,
            "exp": now + 120,
            "nonce": item["nonce"],
        }
        if self.fault in claims:
            claims[self.fault] = {"exp": now - 90, "iat": now + 90}.get(self.fault, "another")
        header = {"kid": "fixture", "alg": "RS256", "typ": "JWT"}
        if self.fault.startswith("no-"):
            claims.pop(self.fault[3:])
        if self.fault == "wrong-kid":
            header["kid"] = "other"
        claims.update(
            {
                "multi": {"aud": ["sag", "another"]},
                "single": {"aud": ["sag"]},
                "future": {"iat": now + 30},
                "beyond": {"iat": now + 33},
                "past": {"iat": now - 328},
                "too-old": {"iat": now - 331},
                "expired-first": {"exp": now - 1},
                "blank": {"sub": " "},
            }.get(self.fault, {})
        )
        unsigned = ".".join(b64(json.dumps(x).encode()) for x in (header, claims))
        signature = self.private.sign(unsigned.encode(), padding.PKCS1v15(), hashes.SHA256())
        if self.fault == "signature":
            signature = bytes(256)
        result = {
            "id_token": unsigned + "." + b64(signature),
            "token_type": "Bearer",
            "access_token": random_value(),
        }

        if self.fault in ("max-response", "big-response"):
            result["pad"] = ""
            result["pad"] = "x" * (131072 + (self.fault == "big-response") - len(json.dumps(result)))
        return result

    def application(self, request, path, fields, data):
        self.count["app" + path] += 1
        if path == "/begin":
            # Simulate an existing business login via a one-use fixture credential.
            assert self.session and request.headers.get("X-Fixture") == self.session
            self.session = None
            browser = random_value()
            rid, state, verifier, link = self.start(include_link=True)
            self.sessions[browser] = (rid, state, verifier, link)
            return (
                200,
                {"Set-Cookie": f"forms={browser}; HttpOnly; SameSite=Lax; Path=/"},
                {"request_id": rid, "approval_url": link},
            )
        cookie = SimpleCookie(request.headers.get("Cookie", "")).get("forms")
        if not cookie:
            raise AccessRefused("cookie")
        browser = cookie.value
        if path == "/review" and browser in self.sessions:
            link = escape(self.sessions[browser][3], quote=True)
            return f"""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
            <title>测试报销单</title><main><h1>报销申请</h1>
            <p>请在 Super-SAG 核对本次使用的资料和权限。</p>
            <a href="{link}">打开授权申请</a></main></html>""".encode()
        if path == "/form" and browser in self.grants:
            return """<!doctype html><html lang="zh-CN"><meta charset="utf-8">
            <title>测试报销单</title>
            <style>body{font:18px sans-serif;margin:40px;color:#183149}button{padding:8px 16px;margin:16px 0}</style>
            <main><h1>报销申请</h1><p>按已授权的财务部指南填写办理期限。</p>
            <button>核验并提交</button><p role="status"></p></main>
            <script>
            document.querySelector('button').onclick=async function(){
              const out=document.querySelector('[role=status]');
              out.textContent='';
              const response=await fetch('/submit',{method:'POST',body:'{}'});
              const value=await response.json();
              out.textContent=response.ok?'已提交，办理期限 '+value.days+' 个工作日':
                response.status===403?'未获授权，未提交':'测试异常';
            };
            </script></html>""".encode()
        if path == "/submit":
            assert request.command == "POST" and request.headers["Origin"] == self.business
            if browser not in self.grants:
                raise AccessRefused("session")
            token = self.grants[browser]
            (scope,) = self.machine(token, "me/knowledge-scopes")["scopes"]
            hits = self.machine(
                token, "knowledge/search", {"scope_id": scope["scope_id"], "query": "TravelPolicy7788"}
            )["hits"]
            (hit,) = hits
            eid = hit["evidence_id"]
            proof = self.machine(token, "knowledge/evidence", {"evidence_id": eid})
            assert self.machine(
                token,
                "knowledge/validate",
                {"purpose": "forward", "target": self.target, "evidence_ids": [eid]},
            )["valid"]
            result = http(self.target["url"], {"model": self.target["model"], "text": proof["content"]})
            self.paused.set()
            assert self.resume.wait(8)
            assert self.machine(token, "knowledge/validate", {"purpose": "save", "evidence_ids": [eid]})[
                "valid"
            ]
            self.saved.append((result["days"], proof["sha256"], proof["revision"]))
            return {"days": result["days"]}
        assert path == "/return"
        if browser not in self.sessions:
            raise AccessRefused("session")
        rid, state, verifier, _ = self.sessions[browser]
        if fields.get("state") != state:
            raise AccessRefused("state")
        del self.sessions[browser]
        grant = self.exchange(fields["code"], verifier)
        assert grant["member_id"] == self.member and grant["tenant_id"] == self.tenant
        assert grant["app_id"] == self.app_id
        assert grant["grant_id"] == rid and grant["audience"] == "rest"
        self.grants[browser] = grant["access_token"]
        return {"approved": True}

    def model(self, request, path, fields, data):
        self.count["model"] += 1
        item = json.loads(data)
        assert path == "/extract" and item["model"] == self.target["model"]
        assert "17 个工作日" in item["text"] and "private" not in item["text"]
        return {"days": 17}

    def submit(self, browser, status, denied=None):
        from urllib.error import HTTPError

        request = Request(
            self.business + "/submit",
            data=b"{}",
            headers={"Cookie": "forms=" + browser, "Origin": self.business},
        )
        try:
            response = build_opener(ProxyHandler({})).open(request, timeout=16)
        except HTTPError as error:
            response = error
        with response:
            assert response.status == status, response.status
            if status == 200:
                assert json.load(response) == {"days": 17}
            else:
                assert json.load(response) == {"denied": denied}
