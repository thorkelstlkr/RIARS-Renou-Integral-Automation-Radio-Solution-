"""Make an administrator on the console, sign in to the panel as it and make its DJ
password, printed alone (riarscast-docker.sh; docs/riarscast-2c2.md). It also turns on the
recording of the DJs, adds a stream at 64 kbps (docs/riarscast-5a.md) and leaves the session in `dj-cookie`. For the CI only."""
import base64, hashlib, hmac, json, ssl, struct, subprocess, sys, time, urllib.request

ORIGIN, USER, PASSWORD = "https://localhost", "dora", "only-for-this-ci-run-2c2"


def totp(secret, step):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    mac = hmac.new(key, struct.pack(">Q", step), hashlib.sha1).digest()
    at = mac[-1] & 15
    return "%06d" % ((struct.unpack(">I", mac[at:at + 4])[0] & 0x7FFFFFFF) % 1000000)


def step():
    return int(time.time()) // 30


console = subprocess.Popen(
    ["docker", "compose", "exec", "-T", "riarscast", "riarscast", "create-admin", USER],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
console.stdin.write(f"{PASSWORD}\n{PASSWORD}\n")
console.stdin.flush()
secret = next(line.split(": ", 1)[1].strip() for line in console.stdout if line.startswith("secret: "))
used = step()
console.stdin.write(totp(secret, used) + "\n")
console.stdin.close()
console.stdout.read()
if console.wait() != 0:
    sys.exit("create-admin failed")

# Caddy's own certificate authority for localhost.
context = ssl._create_unverified_context()
headers = {"Origin": ORIGIN, "Content-Type": "application/json"}


def post(path, body, method="POST"):
    request = urllib.request.Request(ORIGIN + path, json.dumps(body).encode(), headers, method=method)
    with urllib.request.urlopen(request, context=context, timeout=20) as answer:
        cookies = [c.split(";", 1)[0] for c in answer.headers.get_all("Set-Cookie") or []]
        if cookies:
            headers["Cookie"] = "; ".join(cookies)
        text = answer.read()
        return json.loads(text) if text else None


post("/api/login", {"username": USER, "password": PASSWORD})
while step() <= used:  # a code works once
    time.sleep(1)
headers["X-CSRF-Token"] = post("/api/login/totp", {"code": totp(secret, step())})["csrf"]
post("/api/stations/radio-a/dj/recordings", {"on": True, "keep_days": 30}, "PUT")
post("/api/stations/radio-a/bitrates", {"main": 128, "more": [64]}, "PUT")
with open("dj-cookie", "w") as file:
    file.write("Cookie: " + headers["Cookie"])
print(post("/api/account/dj", {"current": PASSWORD})["password"])
