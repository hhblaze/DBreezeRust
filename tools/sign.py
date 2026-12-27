"""Local release signing. Only the interactive sign command can write to Keys."""
import hashlib
import re
from cryptography.hazmat.backends import default_backend
import sys
import tempfile
from pathlib import Path
from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.exceptions import InvalidSignature

ROOT = Path(__file__).resolve().parents[1]
VERSION = re.search(r'^version = "([0-9.]+)"', (ROOT/"Cargo.toml").read_text(), re.M).group(1)
DIST = ROOT / ".artifacts" / "dist" / VERSION
KEYS = ROOT.parent / "Keys"

def public_bytes(key):
    return key.public_key().public_bytes(ser.Encoding.PEM, ser.PublicFormat.SubjectPublicKeyInfo)

def save(key, keys, password):
    if not password:
        raise ValueError("Empty password")
    private = keys / "dbreezerust-release.key"
    public = keys / "dbreezerust-release.pub"
    if public.exists() or private.exists():
        raise FileExistsError("Refusing to overwrite an existing key")
    data = key.private_bytes(ser.Encoding.PEM, ser.PrivateFormat.PKCS8, ser.BestAvailableEncryption(password))
    with private.open("xb") as f:
        f.write(data)
    with public.open("xb") as f:
        f.write(public_bytes(key))

def artifacts(folder):
    files = sorted(folder.glob("dbreeze-*.zip")) + sorted(folder.glob("dbreeze-*.crate"))
    if len(files) != 4:
        raise ValueError("Expected three packages and one source crate")
    return files

def verify(directory, public):
    for path in artifacts(directory):
        data = path.read_bytes()
        sig = Path(str(path)+".sig").read_bytes()
        public.verify(sig, data)
        if hashlib.sha256(data).hexdigest() != Path(str(path)+".sha256").read_text().split()[0]:
            raise ValueError("Bad digest")
        try:
            public.verify(sig, data+b"!")
        except InvalidSignature:
            print("PASS",path.name)
        else:
            raise ValueError("Tampered package passed verification")

def sign(directory, key):
    for path in artifacts(directory):
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != Path(str(path)+".sha256").read_text().split()[0]:
            raise ValueError("Digest mismatch before signing")
        Path(str(path)+".sig").write_bytes(key.sign(data))
    (directory/"dbreezerust-release.pub").write_bytes(public_bytes(key))
    verify(directory,key.public_key())

def interactive():
    from tkinter import Tk, simpledialog, messagebox
    window = Tk()
    window.withdraw()
    window.attributes("-topmost", True)
    artifacts(DIST)
    private = KEYS/"dbreezerust-release.key"
    title = "DBreezeRust · Ed25519"
    prompt = "Пароль закрытого ключа" if private.exists() else "Придумайте пароль для нового ключа Ed25519"
    secret = simpledialog.askstring(title, prompt+"\nДля подписи четырёх предварительных пакетов "+VERSION,show="*",parent=window)
    if not secret:
        sys.exit("Cancelled")
    password = secret.encode()
    if not private.exists():
        if secret != simpledialog.askstring(title,"Повторите пароль",show="*",parent=window):
            messagebox.showerror(title,"Пароли не совпадают. Ключ не создан.")
            sys.exit(1)
        save(Ed25519PrivateKey.generate(),KEYS,password)
    key = ser.load_pem_private_key(private.read_bytes(),password=password,backend=default_backend())
    if not isinstance(key,Ed25519PrivateKey) or public_bytes(key)!=(KEYS/"dbreezerust-release.pub").read_bytes():
        raise ValueError("Wrong signing key")
    sign(DIST,key)
    messagebox.showinfo(title,"Четыре пакета подписаны. Подписи проверены.",parent=window)

def test():
    with tempfile.TemporaryDirectory(dir=ROOT/".artifacts") as temp:
        directory=Path(temp)
        for name in ("dbreeze-1.zip","dbreeze-2.zip","dbreeze-3.zip","dbreeze-1.crate"):
            (directory/name).write_bytes(b"test")
            (directory/(name+".sha256")).write_text(hashlib.sha256(b"test").hexdigest())
        key=Ed25519PrivateKey.generate()
        save(key,directory,b"ephemeral-test")
        loaded=ser.load_pem_private_key((directory/"dbreezerust-release.key").read_bytes(),password=b"ephemeral-test",backend=default_backend())
        sign(directory,loaded)

if __name__=="__main__":
    if sys.argv[1:]==["sign"]:
        interactive()
    elif sys.argv[1:]==["verify"]:
        verify(DIST,ser.load_pem_public_key((KEYS/"dbreezerust-release.pub").read_bytes(),backend=default_backend()))
    elif sys.argv[1:]==["test"]:
        test()
    else:
        sys.exit("Use sign, verify or test")

