"""Minimal passive-mode FTP server for Diffract smoke tests.
Serves one deterministic file at /test.bin. Usage:
  python scripts/ftp-test-server.py [port]
"""
import hashlib
import socket
import sys
import threading

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 39021
CONTENT = b"".join(hashlib.sha256(f"ftp-{i}".encode()).digest() for i in range(4000))[:120000]

def handle(conn):
    f = conn.makefile("rb")
    data_listener = None
    offset = 0
    def send(line):
        conn.sendall((line + "\r\n").encode())
    send("220 DiffractTestFTP ready")
    while True:
        line = f.readline()
        if not line:
            return
        parts = line.decode("utf-8", "replace").strip().split(" ", 1)
        cmd = parts[0].upper()
        arg = parts[1] if len(parts) > 1 else ""
        if cmd == "USER":
            send("331 Password required")
        elif cmd == "PASS":
            send("230 Logged in")
        elif cmd == "TYPE":
            send("200 Type set to I")
        elif cmd == "SYST":
            send("215 UNIX Type: L8")
        elif cmd == "CWD":
            send("250 Directory changed")
        elif cmd == "PWD":
            send('257 "/" is current directory')
        elif cmd == "SIZE":
            send(f"213 {len(CONTENT)}")
        elif cmd == "PASV":
            data_listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            data_listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            data_listener.bind(("127.0.0.1", 0))
            data_listener.listen(1)
            p = data_listener.getsockname()[1]
            send(f"227 Entering Passive Mode (127,0,0,1,{p // 256},{p % 256})")
        elif cmd == "REST":
            try:
                offset = int(arg)
                send("350 Restart position accepted")
            except ValueError:
                send("501 Bad REST")
        elif cmd == "RETR":
            if data_listener is None:
                send("425 No data connection")
                continue
            send("150 Opening data connection")
            dconn, _ = data_listener.accept()
            data_listener.close()
            data_listener = None
            dconn.sendall(CONTENT[offset:])
            dconn.close()
            offset = 0
            send("226 Transfer complete")
        elif cmd == "QUIT":
            send("221 Goodbye")
            return
        else:
            send("502 Command not implemented")

def main():
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", PORT))
    srv.listen(5)
    print(f"FTP test server on {PORT}, file={len(CONTENT)} bytes", flush=True)
    while True:
        conn, addr = srv.accept()
        print(f"connection from {addr}", flush=True)
        threading.Thread(target=handle, args=(conn,), daemon=True).start()

if __name__ == "__main__":
    main()
