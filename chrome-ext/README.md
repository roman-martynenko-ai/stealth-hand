# CUA Bridge: layer B for the user's real Chrome

Layer B = MV3 extension (`extension/`) + native-messaging host (`host/host.js`). The extension drives tabs with
`chrome.debugger` (CDP: `Runtime.evaluate`, `Input.dispatchMouseEvent/KeyEvent`, `Input.insertText`), so clicks, keys and text
are TRUSTED browser input (`isTrusted=true`), delivered into a tab that need not be active, visible or focused (the window may be
occluded or off-screen). The host exposes a JSON-lines named pipe `\.\pipe\cua-chrome-bridge`; the first line of each client must be
`{"auth": "<contents of host/bridge.token>"}`.

Commands (`{id, cmd, tab:{id|title_contains|url_contains}, sel, op, value}`): `ping`, `tabs`, `read`, `act` (click, fill, check, select, key),
`eval`, `detach`; the test-only `open`, `activate`, `close` work ONLY on tabs the bridge opened itself (`refused_not_owned` otherwise).
A tab selector that matches zero tabs gives `no_target`, several gives `ambiguous`; no command ever navigates or closes a tab it did not open.
`sel`: `{id}` | `{css}` | `{role,name,ancestor:{role,name}}`, plus `path:[css...]` to enter same-origin iframes / open shadow roots.
Statuses: `dispatched`, `no_target`, `ambiguous`, `refused_disabled`, `refused_not_owned`, `error`.

## What the user sees
`chrome.debugger.attach` shows the yellow infobar "CUA Bridge started debugging this browser" in each attached tab for as long as it is
attached (`detach` removes it; closing the infobar detaches). This cannot be hidden and is by design of Chrome.

## Limits
Native `<select>` popups are separate widgets CDP cannot click: the bridge uses trusted arrow keys on the focused closed control.
Cross-origin iframes (out-of-process) are not entered by `path` (`why: xorigin`). Pages that block `chrome.debugger` (chrome://, Web Store,
other extensions' pages) cannot be controlled. `chrome.debugger` is refused on a tab where DevTools is already attached.

## Test instance (what was measured)
`bench/m8_chrome.py` launches the installed chrome.exe with `--user-data-dir=<repo>\chrome-test\prof`,
`--load-extension=chrome-ext\extension`, `--window-position=-3000,0`. `host/install_test_instance.py install|uninstall` writes/removes the
HKCU native-host key `com.cua.bridge` (allowed_origins = this extension id only; no profile is modified).

## Install into the user's main profile (NOT DONE; user decision)
1. Chrome blocks `--load-extension` on branded builds and plain CDP on the default profile (Chrome 136+), so the only supported route is
   `chrome://extensions` -> Developer mode ON (user decision) -> "Load unpacked" -> `<repo>\chrome-ext\extension`.
2. Run `python chrome-ext\host\install_test_instance.py install` (registers the host for this extension id; the extension id is fixed by the
   `key` in manifest.json: see EXT_ID.txt).
3. Reload the extension; `ping` over the pipe must answer. Remove: `uninstall` + remove the extension.
