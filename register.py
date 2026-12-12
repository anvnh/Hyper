"""Register the built binary as a per-user Native Messaging host."""
import json,sys,re
from pathlib import Path
exe=Path(sys.argv[1]).resolve(strict=True)
chrome=sys.argv[2]
assert re.fullmatch('[a-p]{32}',chrome)
for vendor,folder,allowed in [
 ('Google\\Chrome','.config/google-chrome/NativeMessagingHosts',dict(allowed_origins=['chrome-extension://'+chrome+'/'])),
 ('Mozilla','.mozilla/native-messaging-hosts',dict(allowed_extensions=['brook@local.download']))]:
    directory=exe.parent/vendor.split('\\')[0] if sys.platform=='win32' else Path.home()/folder
    directory.mkdir(parents=True,exist_ok=True)
    dest=directory/'dev.brook.json'
    dest.write_text(json.dumps(dict(name='dev.brook',description='Hyper link inbox',path=str(exe),type='stdio',**allowed)),encoding='utf8')
    if sys.platform=='win32':
        import winreg
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER,'Software\\'+vendor+'\\NativeMessagingHosts\\dev.brook') as key:
            winreg.SetValueEx(key,'',0,winreg.REG_SZ,str(dest))
