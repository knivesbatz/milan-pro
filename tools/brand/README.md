# tools/brand

Regenerates everything in `assets/brand` (the look and the research behind it are in `assets/brand/BRAND.md`).

- `render.py`: Blender script that ray traces the splash still life the 1993 way (one ray per pixel centre, hard
  shadows, no denoising). Blender runs headless only:
  `blender -b --factory-startup --python tools/brand/render.py -- out.png 184 184`.
- `compose.py`: Python 3 + Pillow + numpy. Calls Blender for each still-life size it needs (headless, no window),
  reduces the pictures to 256 colours, draws the VGA pixel icons, writes the .ico and the SVG, and builds the
  wordmark, the splash, the banners and the installer images.

```
python tools/brand/compose.py                 # writes assets/brand/*
python tools/brand/compose.py --sheet out.png # contact sheet of the delivered files
```

Options: `--blender PATH` (or env `BLENDER`; otherwise the newest `Blender Foundation\*\blender.exe` under
`%LOCALAPPDATA%\Programs` or `%ProgramFiles%`), `--cache DIR` (renders are reused from there; default
`%TEMP%\milan-brand-renders`; delete a render to make it again). A full run takes under a minute. Fonts come from
`%WINDIR%\Fonts` (Times New Roman, Tahoma, Microsoft Sans Serif).

After changing the icon, rebuild the app: `build.rs` embeds `assets/brand/milan-pro.ico`, and the window icon,
in-app logo, splash and About banner are compiled in with `include_bytes!`.
