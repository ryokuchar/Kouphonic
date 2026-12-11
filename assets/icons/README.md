# Application identity

Field and application SVGs share this directory.
Settings → Library → Library fields offers all fourteen explicit icons listed in `FIELD_ICONS_PROVENANCE.json`.
The initial choices for Title, Lyrics and added fields are All songs, Custom tag and Custom tag, respectively.
See `FIELD_ICONS_NOTICE.txt` for ownership and reuse scope.

`app-icon-grad.svg` is the application icon for the title bar, taskbar and notification-area tray.
Keep its gradient and transparency; do not colorize it. `app-icon.svg` remains the theme-colored no-song and missing-artwork placeholder.

The checked-in `app-icon-grad.ico` contains independently rendered transparent 32-bit PNG entries at 16, 20, 24, 32, 40, 48, 64, 96, 128 and 256 pixels.
The Windows MSVC build compiles `app-icon.rc` with the selected Windows SDK resource compiler and links it only into the explicitly named `Kouphonic` application.
An explicit `RC` environment variable can select the compiler executable.
Ordinary builds need no SVG conversion tool or new Cargo dependency.

Regenerate the ICO after editing the gradient SVG.
The generator currently writes to the legacy `dev/target` path, which can expose preserved private products through a compatibility junction.
Route its generated output to `local-private/build/` before running it against a connected private archive.
The commands below describe the tool interface:

```powershell
python dev/scripts/generate-app-icon.py --inkscape 'C:/Program Files/Inkscape/bin/inkscape.com'
python dev/scripts/generate-app-icon.py --check --inkscape 'C:/Program Files/Inkscape/bin/inkscape.com'
```

The generator uses Python's standard library and Inkscape.
Rendered inputs and per-run tool state stay under a fresh `dev/target/app-icon-*` directory, including failed attempts.
With a built Windows executable, validate exact PE resources, alpha, gradient and all native icon sizes using a Python with Pillow installed (Inkscape's bundled Python is sufficient):

```powershell
& 'C:/Program Files/Inkscape/bin/python.exe' dev/scripts/check-app-icon.py --executable local-private/build/target/debug/Kouphonic.exe
```
