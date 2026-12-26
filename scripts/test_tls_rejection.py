"""Offer an untrusted certificate on loopback. Never use real credentials."""
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import sys
import tempfile
import threading


def check(binary, root, postgres):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "cert.pem", root / "key.pem")
    # On macOS a native TLS client may close without an alert. Only
    # recognize that path after OpenSSL actually sent the certificate.
    sent_certificate = threading.Event()
    if sys.platform == "darwin" and hasattr(context, "_msg_callback"):
        def record(_conn, direction, _version, _content, message, _data):
            if direction == "write" and getattr(message, "name", "") == "CERTIFICATE":
                sent_certificate.set()
        context._msg_callback = record
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(15)
        port = listener.getsockname()[1]
        result = []

        def receive():
            conn, _ = listener.accept()
            with conn:
                conn.settimeout(10)
                if postgres:
                    assert conn.recv(8, socket.MSG_WAITALL) == bytes.fromhex("0000000804d2162f")
                    conn.sendall(b"S")
                try:
                    with context.wrap_socket(conn, server_side=True):
                        result.append("accepted")
                except ssl.SSLError as exc:
                    result.append(exc.reason)

        settings = root / "settings.json"
        config = {"db_path": str(root / "memory.db"), "embedding": {"provider": "none"}}
        if postgres:
            private = root / "credentials.json"
            private.write_text(json.dumps({
                "database_url": f"postgres://lab:fixture-secret@127.0.0.1:{port}/lab?sslmode=verify-full"
            }))
            private.chmod(0o600)
            config["credentials_file"] = private.name
        else:
            config["embedding"] = {"provider": "ollama", "model": "probe-model",
                                   "ollama_url": f"https://127.0.0.1:{port}"}
        settings.write_text(json.dumps(config))
        thread = threading.Thread(target=receive, daemon=True)
        thread.start()
        env = {"HOME": str(root), "PATH": os.environ["PATH"]}
        if "LLVM_PROFILE_FILE" in os.environ:
            env["LLVM_PROFILE_FILE"] = os.environ["LLVM_PROFILE_FILE"]
        proc = subprocess.run([binary, "--config", settings, "list" if postgres else "embed"],
                              cwd=root, env=env, capture_output=True, timeout=40)
        thread.join(16)
        assert proc.returncode != 0 and b"fixture-secret" not in proc.stdout + proc.stderr
        if postgres:
            assert b"invalid peer certificate" in proc.stderr
            if result == ["UNEXPECTED_EOF_WHILE_READING"]:
                # SQLx can close without flushing a TLS alert.
                print("PostgreSQL rejected the peer certificate and closed the handshake")
                return
        if (not postgres and result == ["UNEXPECTED_EOF_WHILE_READING"]
                and sent_certificate.is_set() and b"No embedder configured" in proc.stderr):
            print("Peer closed after receiving the untrusted certificate, before handshake completion")
            return
        assert len(result) == 1 and result[0] in (
            "TLSV1_ALERT_UNKNOWN_CA", "SSLV3_ALERT_CERTIFICATE_UNKNOWN",
            "SSLV3_ALERT_BAD_CERTIFICATE"), result
        print("Rejected untrusted certificate before application data:",
              "PostgreSQL verify-full" if postgres else "HTTPS embedding client")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "req.cnf").write_text(
            "[req]\ndistinguished_name=dn\nx509_extensions=ext\n[dn]\n[ext]\n"
            "basicConstraints=critical,CA:FALSE\nsubjectAltName=IP:127.0.0.1\n"
            "extendedKeyUsage=serverAuth\n")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-config", "req.cnf", "-days", "1", "-subj", "/CN=localhost", "-keyout", "key.pem",
                        "-out", "cert.pem"], cwd=root, capture_output=True, check=True)
        for postgres in (False, True):
            check(Path(sys.argv[1]).resolve(), root, postgres)
