# Milan Pro brand (1993, Windows 3.1 retail software)

Everything in this folder is made by `tools/brand/` (see its README): Blender (headless) ray traces the still life,
Python + Pillow + numpy draws the pixel icons, sets the type and builds the panels and the .ico. No third-party
image or font ships; the type is set in Windows system fonts and rendered into the images. Edit the scripts, not the
PNGs.

Since 0.20.0. It replaces the Windows XP-era brand (glossy blue reel, chrome-and-amber wordmark, Luna-blue panels),
which no longer matched the app's 1993 look.

## Research notes (1992-94 desktop software)

Notes in our own words from looking at period splash screens, icons and guidelines; no image was downloaded and no
mark, logo or text is reused.

- **Splash screens, Macintosh imaging and video (Photoshop 2.5 1993, After Effects 2.0 1994, Premiere 4 1994-95):**
  a card the size of a small window, a hairline black frame, a framed picture (a photographic still life or a
  collage), the product name large in a book face, a "Licensed to" block with the owner's name, a status line
  ("Scanning for plug-ins...") and several lines of small legal text.
- **Windows 3.1 retail software (1992-93):** the system's own 3-D look on the splash itself: a raised silver
  (#C0C0C0) panel lit white from the upper left and shaded grey (#808080) on the lower right, pictures set in a
  sunken well, etched grey-and-white rules, MS Sans Serif 8 pt text, the product name in a bold italic face with a
  hard shadow, and Setup's navy progress gauge with the percentage in the middle (navy on white, white on navy).
- **Colour:** VGA's 16 colours were the only fixed ones on most screens (black, maroon, green, olive, navy, purple,
  teal, silver, grey, red, lime, yellow, blue, fuchsia, aqua, white); flat colour in icons and chrome came from
  them. Pictures were 8-bit: an adaptive 256-colour palette with error diffusion (Photoshop's Indexed Color >
  Adaptive > Diffusion), which gives the fine speckle in gradients.
- **Icons (Windows 3.0/3.1 1990-92, System 7 1991):** 32 x 32 pixels (16 x 16 small), drawn pixel by pixel, a black
  outline, a one-pixel bevel (light upper left, dark lower right), few colours, one object, no letters.
- **3D renders of the period (Strata StudioPro, Ray Dream Designer, Infini-D, 3D Studio):** one sample per pixel,
  so edges are jagged; point lights and hard shadows; no bounced light; plastic shading with small sharp white
  highlights; mirror chrome balls and checkerboard floors; a plain or two-colour gradient backdrop. Modern smooth,
  anti-aliased, denoised renders with soft environment light read as 2020s, not 1993.
- **Rejected while designing:** a Macintosh white card with a Garamond name (too plain), a flat geometric
  compositing look, and a chrome-on-neon-grid title (that is 1980s-90s TV titling, not software).

## The look

### Icon

The Milan reel as pixel art in the 16 VGA colours: a blue (#0000FF) flange with a white glint on the upper-left
rim and navy (#000080) on the lower right, a navy back flange one pixel to the right for thickness, five black
windows, a silver hub (white and grey bevel, black spindle), the yellow (#FFFF00) play wedge in front at the lower
right with a white and olive (#808000) bevel, and a black outline round everything. Drawn on its own grid at 16
(windows and hub placed by hand), 20, 24, 32, 40, 48 and 64 px; 96, 128 and 256 px are the 32 px icon enlarged by
whole pixels (3, 4, 8 times) so they stay blocky like a 1993 icon. `milan-pro.svg` is the 32 px icon as pixel runs.

### Still life

A blue plastic film reel standing on a white-and-grey checkerboard, the yellow play wedge in front, a chrome ball
and a strip of film with aqua frames lying before it, under a navy-to-black backdrop. Ray traced with every ray
through the centre of its pixel, no denoising, two point lights with hard shadows, no bounced light, a mirror ball
and a lightly mirrored floor. Rendered at exactly the size each panel shows it (never resampled), then reduced to
256 colours (the 16 VGA colours plus an adaptive 240, error diffusion).

### Panels

Splash, About banner, README header and installer side panels: a raised silver panel with a black outer line and
a 2 px white / grey bevel; the still life in a sunken well (grey / white bevel and a black inner line); "Milan Pro"
in navy Times New Roman Bold Italic with a hard black shadow one step down-right; "NONLINEAR EDITING SYSTEM" in
maroon Tahoma Bold capitals; etched rules; small text in Microsoft Sans Serif drawn without smoothing.

The splash (520 x 320) leaves room under its licence block for `src/ui/splash.rs`: the version at (224, 172), a
status line at y 190 and the Setup gauge at x 224-502, y 206-225 (sunken, white, filled navy, the percentage navy
on white and white on navy). The Start dialog shows the same art without them.

## Palette

| Role | Hex (VGA name) |
|------|-----|
| Panel face / light / shadow / outline | `#C0C0C0` silver / `#FFFFFF` white / `#808080` grey / `#000000` black |
| Wordmark / shadow | `#000080` navy / `#000000` |
| Tag | `#800000` maroon |
| Icon flange / back / glint | `#0000FF` blue / `#000080` navy / `#FFFFFF` |
| Icon wedge / bevel | `#FFFF00` yellow / `#FFFFFF` and `#808000` olive |
| Icon hub | `#C0C0C0` with `#FFFFFF` and `#808080` |
| Gauge | `#000080` fill on `#FFFFFF` |
| Still life | reel `#0000FF`, wedge `#FFFF00`, film frames `#00FFFF`, floor `#FFFFFF` / `#808080`, backdrop `#000080` to black |

## Fonts

Windows system fonts only, rendered into the images: Times New Roman Bold Italic (`timesbi.ttf`, wordmark), Tahoma
Bold (tag), Microsoft Sans Serif (`micross.ttf`, small text, unsmoothed, standing in for the 1992 MS Sans Serif
bitmap font).

## Files

| File | Use |
|------|-----|
| `milan-pro.ico` | Application icon: 16, 20, 24, 32, 40, 48, 64, 96, 128 (32-bit BMP with mask) and 256 (PNG) |
| `milan-pro-16.png`, `milan-pro-32.png` | The in-app logo (`Icon::Logo`), 16 px below 150 % scale, 32 px from 150 % up |
| `milan-pro-256.png`, `milan-pro-512.png` | The icon enlarged by whole pixels, for the window icon, docs and stores |
| `milan-pro.svg` | The 32 px icon as pixel runs |
| `wordmark-800.png` | Wordmark with tag, transparent |
| `splash-520x320.png` | Startup splash and the Start dialog |
| `about-banner-480x120.png` | Help > About banner |
| `readme-banner-960x260.png` | README header |
| `installer/wizard-WxH.png` | Inno Setup WizardImageFile at 100/125/150/175/200% DPI |
| `installer/wizard-small-N.png` | Inno Setup WizardSmallImageFile (the icon alone, transparent) |

`compose.py` ends with a self-check: the .ico reads back with all ten sizes, 32-bit, PNG only at 256.
