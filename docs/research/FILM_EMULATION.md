# Film Emulation: the Fotufilm engine ported to Milan Pro

**Result: Milan Pro's Film Emulation video FX (`milan.fx.film`, `crates/milan-engine/src/film/`) is a Rust port of
the image model of the Fotufilm engine (https://github.com/DhaliwalX/fotufilm-engine, https://fotufilm.com;
Copyright 2026 MUAStudio Inc., Apache-2.0), with its 47 film profiles (CC BY-SA 4.0) shipped beside the app as data.**
It follows fotufilm's stages (scene light, spectral exposure, emulsion spread and halation, development with couplers,
grain, the output medium, display) and fotufilm's way of making them real time (33^3 tables baked per setting, 1D
curve tables, spatial passes for the rest). Where the port departs from fotufilm, this note says so. The effect is
called Film Emulation, not Fotufilm: no trademark rights come with the source.

## 1. What maps to what

| Fotufilm (Swift / Halide / C++) | Milan Pro (`crates/milan-engine/src/film/`) | Notes |
| --- | --- | --- |
| `SpectralGrid`, `Illuminant`, `ColorScience`, `Densitometry`, `WhiteBalance.daylightXY` | `spectral.rs`, `data.rs` | 380-780 nm at 5 nm, CIE 1931 observer, D65, CIE daylight, Planckian, Status A, the colour matrices, Bradford adaptation; same arithmetic. |
| `SpectralRuntime.exposureTable`, `domainExposure`, `sceneLight`, `SpectralLocus`, `anchoredExposure`, `spectralExposure`, `monochromaticExposure`; Halide `exposure_domain`, `creative_exposure` | `recon.rs`, `develop::creative` | The AP0-like exposure domain, the anchored chromaticity table, the cube-face extrapolation and spectral-locus mixture for colours outside Rec.2020. **The reflectance model differs** (section 3). |
| `FilmStockPack.swift`, `FilmStock.swift`, `CharacteristicCurve`, `SampledCharacteristicCurve`, `PushPull`, `ExpiredFilm` | `stock.rs` | Pack decoding (the five spectral kinds), sampled Hermite and analytic curves, development conditions, ageing, grain laws and the granularity anchor. |
| `Halation.swift` (legacy kernel), `HalationReturn`, `FilmBase`, Halide `halation_returned` / `halation_mix` | `halation.rs`, `develop::run` step 2 | Multi-bounce Fresnel ring profile, three-Gaussian simplex fit, return matrix, haze, halo colour. |
| `FilmEngineInvocation.couplerWarp`, Halide `Couplers.h` (`inhibitor_release`, `coupler_inhibition`, `coupler_warp`), `Development.h`, adjacency | `develop.rs` | The legacy neutral-anchored model (`COUPLER_MODEL = 0`) for every stock, with the release diffusion and the Gaussian adjacency effect. |
| Halide `Grain.h`, `Random.h`, the grain block of `FilmEngineInvocation` (aperture response, lattice sigma solve, Poisson clump count) | `develop.rs` (`Grain`) | Clump grain in film dimensions with the stock's density law; the draws come from a normalised Poisson quantile table. |
| `SpectralRuntime.buildTables` (print, direct view, negative, Cineon), `PrintReceiver`, `StatusADyeUnmix`, `printingIllumination`, `releasePrinterLamp`, `solveReflectionPrintSetup`, `reversalBalance`, `neutralDensityBasis`, `negativeViewing`, `PrinterLights`, `CineonLog`; Halide `Print.h` | `print.rs`, `develop::run` step 6 | Kodak Ektacolor Edge, Kodak Vision 2383, Fujifilm ETERNA-CP 3513DI; direct view; light-box negative; Cineon log scan. |
| `SpectralLUT.sample` | `lut.rs` | Tetrahedral interpolation, same six tetrahedra. |
| `FilmFormat.presets` | `film::format` | Gauges and their bases (acetate 0.13 mm, cine 0.135 mm, 120, 4x5 Estar, instax). |

The controls follow fotufilm's (`EditorControlCatalogue.swift`, `resolve/FotufilmBridgeControls.swift`,
`finalcut/Generated/fxplug-parameters.json`): Stock, Film format, Frame coverage; Exposure, Source illuminant (and its
custom temperature), Highlights, Shadows, Saturation, Vibrance; Grain, Grain size, Grain seed, Grain animation;
Halation, Halo colour; DIR couplers, Push / pull, Film age; Output medium, Viewing illuminant, Print exposure and the
release printer's Red, Green and Blue lights. All are keyframable `ParamSpec`s. Not offered (fotufilm controls whose
machinery is not ported): lens filters, diffusion filters, veiling glare, camera preflash, regional tone mask, bleach
bypass, long-exposure reciprocity, colour grade and print finish, Digital Reference / Lab Scan / Telecine, paper grade
and screen CMY, the film (tile) grain model and its colour-grain and layer controls, mottle, Layered Transport,
estimated halation shapes, coupler separation/edge-contrast geometry scales and chromatic fringe.

Presets: Default, then one per film profile, named as fotufilm names the profile. Fotufilm ships no built-in looks
(its app's presets are the user's own), so there are none to port.

## 2. How the spectral model is made real time

As in fotufilm (`SpectralRuntime.tables`, `FOTUFILM_CONFIG_*`):

1. **Exposure table** (per stock, push/age and source light): 33^3 nodes over the locus-enclosing exposure domain,
   each the stock's three layer exposures (normalised, mid-grey = 1) for the light that node stands for. Per pixel:
   the scene colour's chromaticity in that domain samples the table and its radiance scales the result back out.
   The stock-independent part (which reflectance or locus light each node stands for) is solved once per process
   (`recon::cells`, about 0.13 s on 16 threads) and each table then takes a few milliseconds.
2. **Curves**: each layer's characteristic curve as an 8192-entry table over log exposure -8..8 (fotufilm uses
   2048), the coupler warp as fotufilm's 128-sample table.
3. **Film table** (per stock, medium, viewing light, printer lights): 33^3 nodes over the film's density cube giving
   the relative log energy each paper record receives (a print), display light (direct view, negative) or printing
   density (Cineon).
4. **Paper table** (per paper, viewing light, monochrome): 33^3 nodes over the paper's density cube giving display
   light through the Status A dye unmix, the viewing lamp and Bradford adaptation; shared by every stock.

Tables are cached (a few of each, newest first) and rebuilt only when a setting they depend on changes: a stock's
first frame costs about 10-50 ms of baking, later frames none. Emulsion MTF, halation, coupler diffusion, adjacency,
grain and the enlarger blur are separate spatial passes on f32 planes; wide Gaussians run on fotufilm's decimated grid
(box down, Gaussian, bilinear up). On a Vulkan GPU the same passes run as WGSL compute passes (section 7.2), the tables
uploaded once per setting.

## 3. Approximations and differences

- **Reflectance recovery (the main one).** fotufilm recovers the reflectance a Rec.2020 colour stands for from a
  posterior table fitted to measured reflectance libraries (`rec2020-reflectance-prior.coeff`; USGS, rawtoaces,
  natural-object, plant and skin data sets, some CC BY 4.0). That table is not shipped: Milan uses the smooth, bounded
  three-coefficient sigmoid spectra of Jakob and Hanika ("A Low-Dimensional Function Space for Efficient Spectral
  Upsampling", Eurographics 2019), solved per colour so the spectrum under D65 reproduces it exactly. Neutrals and
  moderate colours expose the layers almost as the prior does (any physical flat-ish spectrum gives the same layer
  ratios); saturated colours, where the prior's spectra are measured shapes and the sigmoid's are box-like, expose them
  somewhat differently, so hue and saturation of strong colours are where Milan's render departs most from fotufilm.
- **Couplers.** Every stock takes the legacy neutral-anchored warp model. fotufilm renders its schema-4 stocks
  (couplerGeometry) with the forward-compensated model (`COUPLER_MODEL = 1`, per-row loop-gain scaling and a pointwise
  cross share); both leave neutrals untouched and use the same inhibition matrix and release law, but colours on those
  stocks differ slightly. Donor (fourth) layers of the Fuji stocks are not modelled.
- **Grain.** fotufilm's clump model, with the draws from its normalised 1024-quantile Poisson table (its preview
  sampler) instead of the exact Poisson loop, and silver grain's lattice width from the Gaussian clump rule instead of
  the Boolean-field covariance. The film (tile) grain model and mottle are not ported. Grain size scales the clump size.
- **Halation.** The legacy three-Gaussian kernel (fotufilm's default); the annular and calibrated profiles are not
  ported. Blurs use Gaussians on the decimated grid where fotufilm uses box pyramids.
- **Highlights / shadows** key on the pixel's own metered stops (fotufilm's regional tone mask is off).
- **Output media.** Three print stocks, direct view, the light-box negative and the Cineon scan. Digital Reference
  (fotufilm's editor default for negatives), Lab Scan, Telecine, the other papers (Endura, Crystal Archive, 2393, 5386,
  CP30, 3521XD, Ilfochrome) and print surface, bleach bypass, Callier and printer-profile options are not ported. A
  stock's own medium is its native print (Vision stocks on 2383, Eterna on ETERNA-CP), else Ektacolor Edge for a
  negative and direct view for a transparency or instant film; a slide asked for a print is shown directly.
- **Frame scale.** Pixels per millimetre are the picture's short side over the gauge's frame height times the frame
  coverage.
- **SDR delivery.** A directly viewed transparency takes fotufilm's 0.7 highlight shoulder; prints are bounded by their
  paper white.

## 4. Colour pipeline in Milan

fotufilm works in linear Rec.2020 scene light and delivers linear Display P3. At the effect's boundary:

- **8-bit projects** (display-referred Rec.709 coded with the compositing gamma 2.222): each pixel is un-premultiplied,
  decoded to linear light (white = 1.0, so a mid-grey of 0.18 meters as the film's mid-grey), converted Rec.709 to
  Rec.2020, filmed, converted Display P3 to Rec.709, clamped and coded back with the same gamma, and premultiplied with
  its own alpha. Transparent pixels pass through. Projects that do not use the effect are untouched
  (`bitexact::eight_bit_*` hold).
- **Float projects** (R40b): the working values are decoded with the working space's transfer and converted from its
  primaries (Rec.709, Rec.2020, ACES AP0/AP1) to Rec.2020; the result goes back through Rec.709 to the working
  primaries and transfer. Scene-linear HDR light above 1.0 exposes the film as more light (it reaches the shoulder
  instead of clipping).
- **Cineon Log** writes code values (445 at mid-grey of 1023) as the working values, not as light: it is a log image
  for grading.

## 5. Parity and what could not be verified

`film::tests` ports the fotufilm tests that state numbers: illuminant A at (0.4476, 0.4074) and D-series daylight on
D65 (`IlluminantTests`); the acetate base's 42.51 degree critical angle and 0.238 mm halo radius, Fresnel limits, the
returned-fraction round trip, edge spread 0.5 at the edge, mix and return-matrix rows (`HalationTests`); Status A
bands, the RA-4 neutral sum 0.45-1.15, paper white, release-print LAD white and the reflection setup grey of
10^-0.744 (`DensitometryTests`); sampled-curve inversion and continuity (`SampledCharacteristicCurveTests`); a decade of
age as one stop and 0.08 D of fog, blue first, grain rising with fog (`ExpiredFilmTests`); the release law and the warp
table's inversion (`CouplerTests`, to fotufilm's 5e-4 on its synthetic stock, 2e-3 on the digitised profiles whose
kinked records the 128-sample table follows less closely). All pass. Further invariants: every one of the 47 profiles
prints a mid-grey at 18% (paper) or at its slide balance, neutral within 1%; couplers leave neutrals alone; a tungsten
stock is neutral under its own light and blue in daylight; halation lights the dark side of an edge, red first.

Not verified: per-pixel agreement with fotufilm's own renders. The repository holds no golden images or numeric
outputs of whole frames (its parity tools, `resolve/tests/ParityFrame.cpp` and `Sources/fotufilm-parity`, generate
frames and compare two of its own renderers at run time), its README has no sample pictures, and running fotufilm's
apps or builds was out of scope. The visual check was therefore done by eye against what fotufilm's documentation
says each stock and medium does (section 6). Expect differences on saturated colours (section 3).

## 6. Visual check

`cargo test --release -p milan-engine -- --ignored film_contact_sheets` renders, through Milan's render path (a PNG
sequence), 18 combinations of stock and medium on a generated chart (ColorChecker-like patches, skin tones, grey and
hue ramps, a light in a dark field) and on the demo footage (testsrc2), into `%TEMP%\milan-review\film\`. Judged by eye:
photo-paper prints hold mid-grey and press the toe into deep blacks; Portra is softer and warmer than Ektar, whose
blues and reds are the most saturated of the negatives; Vision and Eterna on print film are contrastier and darker (a
release print's mid-grey sits near 11% under its LAD-adapted white), Eterna on ETERNA-CP the most muted; the slides
are saturated with bright highlights; black-and-white stocks render colours by their panchromatic sensitivity with
visible grain; LomoChrome Purple turns greens purple; the negative shows its orange mask; the Cineon scan is flat.
Halation at the stocks' measured strengths is subtle on SDR material (fotufilm calls the measured returns "all but
invisible on their own"); at 8x on CineStill 800T a red fringe shows around the light and the white patches. The
character matches what fotufilm's documentation says of each stock and medium; fotufilm's own renders could not be
compared (section 5).

## 7. Speed

Measured with `cargo test --release -p milan-engine --lib film::tests::bench -- --ignored --nocapture` on the
development machine (AMD Ryzen Z1 Extreme, 8 cores / 16 threads); see section 7.1 for the numbers. Milan's playback
preview (Preview, Auto) renders a 1080p project at 960x540.

### 7.1 Numbers

Milliseconds per frame of `film::render` (mean of 5, tables already baked; grain, halation and couplers at each stock's
defaults; the stock's own output medium), 2026-11-30, the machine otherwise idle. The develop keeps its planes between
frames (`develop::Kept`): a 1080p frame works through some forty planes of 8 MB, and fresh ones cost page faults that
Windows serves one at a time, which had been a fifth to a third of a frame's time (the first column of each pair is
before that change, measured the same day):

| Stock (medium) | 960x540, 16 threads | 1920x1080, 16 threads | 960x540, 1 thread |
| --- | --- | --- | --- |
| Portra 400 (Ektacolor Edge) | 31.6 / 20.7 | 97.9 / 77.1 | 131 / 113 |
| Vision3 250D (Vision 2383) | 30.1 / 21.4 | 94.0 / 79.7 | 129 / 130 |
| Ektachrome E100 (direct view) | 23.7 / 16.4 | 72.2 / 57.8 | 96 / 92 |
| Tri-X 400 (Ektacolor Edge) | 28.3 / 18.2 | 74.9 / 60.7 | 105 / 100 |

On the CPU, at Preview (Auto), 960x540 for a 1080p project, a frame takes 16-21 ms; at full 1080p (Best, the render)
58-80 ms. The stage split at 1080p (Portra): exposure table 6, emulsion MTF 5, halation 11, couplers and adjacency 16,
grain 7, development 13, print 17 ms. The first frame of a new stock or medium also bakes its tables (10-50 ms), and
the first use of the effect in a session solves the shared exposure-domain cells (about 0.13 s).

### 7.2 On the GPU

`crates/milan-engine/src/gpu/film.rs` and `film.wgsl` run `develop::run` and the display step as compute passes over
f32 planes in storage buffers: the exposure, film and paper tables, the curves and the warp are uploaded once per
prepared setting and kept; every per-frame decision (which stages run, each Gaussian's taps, the decimated grids, the
grain's quantile table and lattice blur) is the CPU code's own, so the GPU draws the same grain from the same seed,
frame and pixel. Develop and print are one pass when no enlarger blurs between them, and the grain field's vertical
blur is read inside it. The 8-bit GPU compositor runs the FX texture to texture as an event, track, adjustment or
output FX (`GpuPort::Film`); a piece the CPU code makes inside a frame the GPU composes (a masked event, the events of
a float project) hands its film to the same GPU and reads the planes back (`gpu::film::offload`). Without Vulkan, or
on a frame too large for the device's storage buffers, the CPU code runs it.

Parity (`gpu::film::tests`): ten stock and medium pairs (the three papers, direct view, black and white, CineStill's
halation, instant film, the negative, the Cineon scan) at three parameter sets and four stages (exposure and print;
then halation; couplers and adjacency; grain): the 8-bit result within 1 in 255 of `film::apply`, the float planes
within 1.4e-5 (relative above 1) of `film::render`; the grain field (grained less clean) within 1e-3 of its RMS of the
CPU's. Inside the compositors (event, track, adjustment, output FX, a masked event, a float project) the frames are
within 1 in 255, and the float frame within 1e-3. The contact sheets of section 6 rendered on the GPU differ from the
CPU's by at most 1 in 255 (on 548 of 7.3 million channels).

Milliseconds per frame on the same machine (`bench_film` in `gpu/film.rs`, median of 15; the Radeon 780M of the Z1
Extreme through Vulkan): the GPU column includes uploading the picture and waiting for the passes, as the 8-bit
compositor runs it (the frame stays on the GPU for the preview); *read back* adds the readback a render takes; *float
piece* is a float project's event: the scene-light planes uploaded, the film, the display planes read back.

| Picture | Stock | CPU (`film::apply`) | GPU | GPU, read back | GPU, float piece |
| --- | --- | --- | --- | --- | --- |
| 1920x1080 | Portra 400 | 81.6 | 15.7 | 18.8 | 29.4 |
| 1920x1080 | Vision3 250D | 88.1 | 16.8 | 19.9 | 30.3 |
| 1920x1080 | Ektachrome E100 | 66.7 | 13.5 | 17.1 | 28.5 |
| 1920x1080 | Tri-X 400 | 73.9 | 13.8 | 16.9 | 28.3 |
| 960x540 | Portra 400 | 24.2 | 4.7 | 6.7 | 8.5 |
| 960x540 | Vision3 250D | 23.9 | 5.0 | 7.1 | 8.7 |
| 960x540 | Ektachrome E100 | 19.7 | 4.1 | 6.4 | 8.1 |
| 960x540 | Tri-X 400 | 21.5 | 4.4 | 6.9 | 8.6 |

The passes are bound by memory bandwidth (about 1 ms per full-frame pass at 1080p on this integrated GPU); fourteen
of them run at full size for Portra (exposure, the MTF's two, two decimated halation scales down and up, the return,
activation, the coupler diffusion's two, the grain draws and their horizontal blur, develop with print).
