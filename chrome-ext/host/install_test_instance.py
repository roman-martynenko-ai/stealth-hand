"""Register the native host for the TEST instance only (HKCU NativeMessagingHosts key restricted to our extension id).
Usage: install_test_instance.py install|uninstall.  Never touches a Chrome profile; the user's profiles do not have the extension."""
import json, os, sys, winreg, secrets
HERE = os.path.dirname(os.path.abspath(__file__))
EXT_ID = open(os.path.join(HERE, "..", "EXT_ID.txt")).read().strip()
KEY = r"Software\Google\Chrome\NativeMessagingHosts\com.cua.bridge"
man = os.path.join(HERE, "com.cua.bridge.json")
if sys.argv[1] == "install":
    json.dump({"name": "com.cua.bridge", "description": "CUA Bridge", "path": os.path.join(HERE, "host.bat"), "type": "stdio",
               "allowed_origins": [f"chrome-extension://{EXT_ID}/"]}, open(man, "w"), indent=1)
    tok = os.path.join(HERE, "bridge.token")
    if not os.path.exists(tok): open(tok, "w").write(secrets.token_hex(24))
    k = winreg.CreateKey(winreg.HKEY_CURRENT_USER, KEY); winreg.SetValueEx(k, "", 0, winreg.REG_SZ, man); winreg.CloseKey(k)
    print("installed", EXT_ID)
else:
    try: winreg.DeleteKey(winreg.HKEY_CURRENT_USER, KEY); print("removed")
    except OSError: print("absent")
