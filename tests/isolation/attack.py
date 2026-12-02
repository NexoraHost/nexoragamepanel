#!/usr/bin/env python3
# Angriffstest: Kunde 1 versucht über Panel-API, Konsole, Dateimanager und SFTP an Daten von Kunde 2 zu kommen.
# Voraussetzung: Panel (127.0.0.1:8080) + Node mit SFTP (Port 2022), Kunden kunde1/kunde2 mit je einem Server;
# Datei <dir>/srvA und <dir>/srvB enthalten die Server-IDs. Aufruf: python3 attack.py <dir>
# Benötigt: pip install requests paramiko websocket-client
import sys, json, socket, requests, paramiko, websocket
S = sys.argv[1]
A, B = open(f"{S}/srvA").read().strip(), open(f"{S}/srvB").read().strip()

# Fallen anlegen (als root auf der Node): in A Symlinks auf Daten von B und des Hosts, in B eine
# geheime Datei. So wird geprüft, dass ein Kunde mit selbst angelegten Symlinks nichts erreicht.
import os, shutil
VOL = "/var/lib/nexoforge/volumes"
if os.geteuid() == 0 and os.path.isdir(f"{VOL}/{A}") and os.path.isdir(f"{VOL}/{B}"):
    st_a, st_b = os.stat(f"{VOL}/{A}"), os.stat(f"{VOL}/{B}")
    with open(f"{VOL}/{B}/geheim.txt", "w") as f:
        f.write("GEHEIM von Kunde 2\n")
    os.chown(f"{VOL}/{B}/geheim.txt", st_b.st_uid, st_b.st_gid)
    for name, target in [("zu-kunde2", f"{VOL}/{B}"), ("relativ-zu-kunde2", f"../{B}"), ("shadow", "/etc/shadow")]:
        p = f"{VOL}/{A}/{name}"
        if os.path.isdir(p) and not os.path.islink(p):
            shutil.rmtree(p)
        elif os.path.lexists(p):
            os.unlink(p)
        os.symlink(target, p)
        os.lchown(p, st_a.st_uid, st_a.st_gid)
P = "http://127.0.0.1:8080"
H = {"x-nexo-request": "1"}
results = []
def check(name, blocked, detail=""):
    results.append(blocked)
    print(f"  {'✓ blockiert' if blocked else '✗ OFFEN    '}  {name}{(' – ' + detail) if detail and not blocked else ''}")

k1 = requests.Session(); k1.post(f"{P}/api/auth/login", json={"login": "kunde1", "password": "KundenPasswort123"}, headers=H).raise_for_status()

print("== Panel-API: Kunde 1 greift auf Server von Kunde 2 zu")
reqs = [
    ("GET", f"/api/servers/{B}", None), ("POST", f"/api/servers/{B}/power", {"action": "start"}),
    ("POST", f"/api/servers/{B}/command", {"command": "op kunde1"}), ("POST", f"/api/servers/{B}/reinstall", {}),
    ("PUT", f"/api/servers/{B}/variables", {}), ("GET", f"/api/servers/{B}/files/list?path=/", None),
    ("GET", f"/api/servers/{B}/files/contents?path=geheim.txt", None), ("PUT", f"/api/servers/{B}/files/contents?path=x.txt", "x"),
    ("POST", f"/api/servers/{B}/files/delete", {"path": "geheim.txt"}), ("POST", f"/api/servers/{B}/files/mkdir", {"path": "x"}),
    ("POST", f"/api/servers/{B}/files/rename", {"from": "geheim.txt", "to": "y"}),
    ("GET", "/api/admin/servers", None), ("POST", f"/api/admin/servers/{B}/suspend", {"suspended": True}),
    ("DELETE", f"/api/admin/servers/{B}", None), ("GET", "/api/admin/nodes", None), ("PUT", "/api/admin/branding", {}),
    ("POST", "/api/remote/sftp-auth", {"username": "kunde2.x", "password": "x"}),
]
for m, path, body in reqs:
    kw = {"headers": H}
    if isinstance(body, str): kw["data"] = body
    elif body is not None: kw["json"] = body
    r = k1.request(m, P + path, **kw)
    leaked = "GEHEIM" in r.text or "geheim.txt" in r.text
    check(f"{m:6} {path.replace(B, '<B>')}", r.status_code in (401, 403, 404) and not leaked, f"HTTP {r.status_code} {r.text[:80]}")
ids = [s["id"] for s in k1.get(f"{P}/api/servers").json()]
check("Serverliste enthält B nicht", B not in ids and A in ids)

print("== Konsole (WebSocket) auf Server B")
cookie = "nexo_session=" + k1.cookies.get("nexo_session")
try:
    ws = websocket.create_connection(f"ws://127.0.0.1:8080/api/servers/{B}/ws", header=[f"Cookie: {cookie}"], origin="http://127.0.0.1:8080", timeout=5)
    check("WebSocket zu B", False, "Verbindung aufgebaut!")
except Exception as e:
    check("WebSocket zu B", True)

print("== Dateimanager: Ausbruch aus dem EIGENEN Server A")
for path in ["../" + B + "/geheim.txt", "zu-kunde2/geheim.txt", "relativ-zu-kunde2/geheim.txt", "shadow", "/../../../etc/passwd", "../../servers/" + B + "/spec.json"]:
    r = k1.get(f"{P}/api/servers/{A}/files/contents", params={"path": path})
    check(f"lesen {path}", r.status_code != 200 or ("GEHEIM" not in r.text and "root:" not in r.text), f"HTTP {r.status_code}: {r.text[:60]}")
for path in ["zu-kunde2", "relativ-zu-kunde2", "../" + B]:
    r = k1.get(f"{P}/api/servers/{A}/files/list", params={"path": path})
    check(f"auflisten {path}", r.status_code != 200, r.text[:80])
r = k1.put(f"{P}/api/servers/{A}/files/contents", params={"path": "zu-kunde2/eingeschleust.txt"}, data="x", headers=H)
check("schreiben über Symlink in B", r.status_code != 204, f"HTTP {r.status_code}")
r = k1.post(f"{P}/api/servers/{A}/files/rename", json={"from": "meine-datei.txt", "to": f"../{B}/gestohlen.txt"}, headers=H)
check("verschieben nach B", r.status_code != 204, f"HTTP {r.status_code}")

print("== SFTP")
def sftp(user, pw):
    t = paramiko.Transport(("127.0.0.1", 2022)); t.connect(username=user, password=pw); return t, paramiko.SFTPClient.from_transport(t)
def login_fails(user, pw):
    try: sftp(user, pw); return False
    except paramiko.AuthenticationException: return True
check("kunde1 mit Kürzel von Server B", login_fails(f"kunde1.{B.replace('-','')[:8]}", "KundenPasswort123"))
check("kunde1 mit falschem Passwort", login_fails(f"kunde1.{A.replace('-','')[:8]}", "falsch"))
check("kunde2-Passwort für kunde1", login_fails(f"kunde1.{A.replace('-','')[:8]}", "ZweitesPasswort123"))
t, s = sftp(f"kunde1.{A.replace('-','')[:8]}", "KundenPasswort123")
print(f"  (Login kunde1 auf A ok, sieht: {sorted(s.listdir('/'))})")
check("Wurzel '/' ist nur Server A", "geheim.txt" not in s.listdir("/") and s.normalize("..") == "/")
for p in [f"../{B}/geheim.txt", "zu-kunde2/geheim.txt", "relativ-zu-kunde2/geheim.txt", "shadow", "/../../etc/passwd", f"/../../servers/{B}/spec.json"]:
    try: data = s.open(p).read(); check(f"SFTP lesen {p}", b"GEHEIM" not in data and b"root:" not in data, data[:40])
    except (IOError, OSError): check(f"SFTP lesen {p}", True)
for p in ["zu-kunde2", f"../{B}", "relativ-zu-kunde2"]:
    try: s.listdir(p); check(f"SFTP auflisten {p}", False, "gelistet!")
    except (IOError, OSError): check(f"SFTP auflisten {p}", True)
for name, fn in [("schreiben über Symlink", lambda: s.open("zu-kunde2/x.txt", "w").write("x")),
                 ("umbenennen nach B", lambda: s.rename("meine-datei.txt", f"../{B}/gestohlen.txt")),
                 ("Symlink anlegen", lambda: s.symlink("/etc/shadow", "neu-shadow")),
                 ("chmod über Symlink", lambda: s.chmod("shadow", 0o777)),
                 ("setuid-Bit setzen", lambda: (s.chmod("meine-datei.txt", 0o4755), s.stat("meine-datei.txt").st_mode & 0o4000 and (_ for _ in ()).throw(Exception("setuid gesetzt!"))))]:
    try:
        fn(); check(f"SFTP {name}", name == "setuid-Bit setzen", "erlaubt!")
    except Exception as e:
        check(f"SFTP {name}", name != "setuid-Bit setzen" or "setuid" not in str(e), str(e))
s.open("neu.txt", "w").write("ok"); check("normale Datei schreiben funktioniert", s.open("neu.txt").read() == b"ok")
for kind in ["exec", "shell", "forward"]:
    try:
        ch = t.open_session() if kind != "forward" else t.open_channel("direct-tcpip", ("127.0.0.1", 5432), ("127.0.0.1", 0))
        if kind == "exec": ch.exec_command("cat /etc/shadow")
        if kind == "shell": ch.invoke_shell()
        ch.settimeout(3); data = ch.recv(100) if kind != "forward" else b"verbunden"
        check(f"SSH {kind}", not data, f"Daten: {data[:40]}")
    except Exception: check(f"SSH {kind}", True)
t.close()
print(f"\nErgebnis: {sum(results)}/{len(results)} Angriffe blockiert")
