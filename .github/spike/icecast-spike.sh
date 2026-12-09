#!/usr/bin/env bash
# RIARSCast phase 1b spike (temporary, removed before merge). Prints RESULT lines.
set -u
W=$(mktemp -d); cd "$W"
G=$(openssl rand -hex 16)   # global source password, never given to a station
ADMIN=$(openssl rand -hex 16)
result() { echo "RESULT $1: $2"; }

config() { # $1 = file, $2 = mounts block
cat > "$1" <<XML
<icecast>
  <limits><sources>10</sources><clients>20</clients></limits>
  <authentication>
    <source-password>$G</source-password>
    <admin-user>admin</admin-user><admin-password>$ADMIN</admin-password>
  </authentication>
  <hostname>127.0.0.1</hostname>
  <listen-socket><port>8000</port><bind-address>127.0.0.1</bind-address></listen-socket>
  $2
  <paths><logdir>$W</logdir><webroot>/usr/share/icecast2/web</webroot><adminroot>/usr/share/icecast2/admin</adminroot><pidfile>$W/icecast.pid</pidfile></paths>
  <logging><errorlog>error.log</errorlog><accesslog>access.log</accesslog><loglevel>3</loglevel></logging>
</icecast>
XML
}
source_to() { # $1 user $2 pass $3 mount -> pid
  ffmpeg -nostdin -loglevel error -re -f lavfi -i sine=frequency=440 -ac 2 -c:a libmp3lame -b:a 64k \
    -content_type audio/mpeg -f mp3 "icecast://$1:$2@127.0.0.1:8000$3" >"src${3//\//_}.log" 2>&1 &
  echo $!
}
alive() { kill -0 "$1" 2>/dev/null && echo yes || echo no; }
listen_bytes() { # $1 mount $2 seconds
  curl -s -m "$2" "http://127.0.0.1:8000$1" -o - 2>/dev/null | wc -c
}
mounts_live() { curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -o '<source mount="[^"]*"' | tr '\n' ' '; }
stop_all() { pkill -f "icecast://" ; pkill icecast2; sleep 1; }

echo "== icecast2 $(icecast2 -v 2>&1 | head -1)"

# ---------- B: per-mount passwords in icecast.xml, reload with SIGHUP ----------
PA=$(openssl rand -hex 12); PB=$(openssl rand -hex 12)
config b1.xml "<mount type=\"normal\"><mount-name>/radio-a.mp3</mount-name><username>src-a</username><password>$PA</password></mount>"
icecast2 -c b1.xml -b >/dev/null 2>&1; sleep 2
A=$(source_to src-a "$PA" /radio-a.mp3); sleep 3
result "B.1 source A with its own password connects" "$(alive $A) [$(mounts_live)]"
W1=$(source_to source "$G" /radio-a2.mp3); sleep 3
result "B.2 global password on an undeclared mount (want: rejected)" "connected=$(alive $W1)"
W2=$(source_to src-a wrong /radio-a.mp3); sleep 3
result "B.3 wrong password (want: rejected)" "connected=$(alive $W2)"
( listen_bytes /radio-a.mp3 70 > listenerA.bytes ) &
LP=$!
sleep 5
config b1.xml "<mount type=\"normal\"><mount-name>/radio-a.mp3</mount-name><username>src-a</username><password>$PA</password></mount><mount type=\"normal\"><mount-name>/radio-b.mp3</mount-name><username>src-b</username><password>$PB</password></mount>"
kill -HUP "$(cat icecast.pid)"; sleep 3
B=$(source_to src-b "$PB" /radio-b.mp3)
sleep 60
result "B.4 after SIGHUP, source A still connected (want: yes)" "$(alive $A)"
result "B.5 after SIGHUP, new mount B with its password works" "$(alive $B) [$(mounts_live)]"
wait $LP; result "B.6 listener on A kept receiving across the reload (64 kbit/s x 70 s ~ 560000 bytes)" "$(cat listenerA.bytes) bytes"
grep -i -E "reload|error|warn" error.log | tail -5 | sed 's/^/  log: /'
stop_all

# ---------- A: URL authentication for sources on a default mount ----------
cat > auth.py <<'PY'
import http.server, urllib.parse, sys
creds = {"/radio-a.mp3": ("src-a", sys.argv[1]), "/radio-b.mp3": ("src-b", sys.argv[2])}
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = urllib.parse.parse_qs(self.rfile.read(int(self.headers.get("Content-Length", 0))).decode())
        f = {k: v[0] for k, v in body.items()}
        ok = creds.get(f.get("mount")) == (f.get("user"), f.get("pass"))
        print("auth", f.get("action"), f.get("mount"), f.get("user"), "->", ok, flush=True)
        self.send_response(200)
        if ok: self.send_header("icecast-auth-user", "1")
        self.end_headers()
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", 9000), H).serve_forever()
PY
python3 auth.py "$PA" "$PB" > auth.log 2>&1 & AP=$!
sleep 1
config a1.xml "<mount type=\"default\"><authentication type=\"url\"><option name=\"stream_auth\" value=\"http://127.0.0.1:9000/auth\"/></authentication></mount>"
icecast2 -c a1.xml -b >/dev/null 2>&1; sleep 2
A=$(source_to src-a "$PA" /radio-a.mp3); B=$(source_to src-b "$PB" /radio-b.mp3); sleep 3
result "A.1 sources with their own passwords connect through URL auth" "a=$(alive $A) b=$(alive $B) [$(mounts_live)]"
X=$(source_to src-a "$PB" /radio-a.mp3?x); sleep 3
result "A.2 wrong password (want: rejected)" "connected=$(alive $X)"
Y=$(source_to source "$G" /radio-c.mp3); sleep 3
result "A.3 global password on a new mount (want: rejected)" "connected=$(alive $Y)"
Z=$(source_to src-a "$PA" /radio-b.mp3); sleep 3
result "A.4 station A's password on station B's mount (want: rejected)" "connected=$(alive $Z)"
result "A.5 auth calls seen" "$(grep -c auth auth.log)"; sed 's/^/  auth: /' auth.log | head -8
grep -i -E "auth|error|warn" error.log | tail -5 | sed 's/^/  log: /'
stop_all; kill $AP

# ---------- riars-server: SIGTERM saves the session and exits ----------
S="$GITHUB_WORKSPACE/target/debug/riars-server"
mkdir st && cd st
RIARS_API_TOKEN=spiketokenspiketokenspiketoken01 "$S" --remote-profile --bind 127.0.0.1 --port 31100 --db-path ./riars_library.db > server.log 2>&1 &
SP=$!; sleep 4
curl -s -X POST -H "Authorization: Bearer spiketokenspiketokenspiketoken01" -H "Content-Type: application/json" -d '{"level":0.37}' http://127.0.0.1:31100/api/v1/player/volume >/dev/null
sleep 1
T0=$(date +%s%N); kill -TERM $SP; wait $SP; CODE=$?; T1=$(date +%s%N)
result "S.1 riars-server exit code after SIGTERM (want: 0)" "$CODE in $(( (T1-T0)/1000000 )) ms"
result "S.2 log lines" "$(grep -E 'Stopping|Session saved' server.log | sed 's/.*\] //' | tr '\n' '|')"
result "S.3 volume in the saved session (want: 0.37)" "$(grep -o '"volume":[^,}]*' riars_session.json)"
