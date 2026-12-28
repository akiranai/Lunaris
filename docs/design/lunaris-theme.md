# The Lunaris look: a style guide

This describes how Lunaris looks and feels **as of version 6**, so another app can share the look. The values come from the app's own stylesheet (`renderer/css/observatory.css`, the `:root` block). The files `lunaris-tokens.css` and `lunaris-tokens.json` next to this guide hold the same values, and a test (`renderer/tests/tokens-doc.test.mjs`) fails if they drift apart: if a token is in the stylesheet but missing from the css, the json or this guide, or if a value differs.

The guide covers, in order: colour, type, spacing, cards and controls (sections 2 to 7), the mark and the dial (8, 9), the sky with its six styles, the glass, the painted lake and the time-of-day tints (10), motion, page turns, rolling numbers and the pointer glow (11 to 13), the mini window's moon view, the quick-jump box, the constellation panel, dialogs and tables (14 to 18), the writing voice, do and don't (19, 20), how to use it elsewhere (21) and a checklist for bringing an older app to this look (22). Each look has three parts: the **recipe** (what it looks like), the **rule** (motion and cost), and **in another toolkit** (what a Qt/QML or GTK app should do).

## 1. The idea

A moonlit observatory. Deep night blues, a warm gold accent like lamplight, ivory text, and a calm pace. Cards float over a quiet sky; numbers sit in thin rings like gauges on an instrument. Nothing shouts. Gold means "this is yours to act on", teal means "all is well", rose and red mean "look at this".

Three words to design by: **night, lamplight, calm**.

## 2. Colour

Hex values are exact. "Text on" says what it is meant to sit on.

### Surfaces

| Token | Value | Use |
|---|---|---|
| `--bg` | `#0B0E20` | Window background, deep night blue. Also the colour behind everything before the sky draws. |
| `--bg-glow` | `#8476E6` | Lavender glow low in the sky. |
| `--bg-glow-2` | `#E59AAE` | Rose haze near the horizon. |
| `--panel` | `#171B38` | Solid panels, dialogs, menus, inputs. |

Derived (written as `color-mix` of the tokens above, so a new palette flows through): `--card` is the panel at 66% opacity, `--card-edge` a 10% lavender line, `--divider` 8% lavender, `--line` 14% lavender, `--nav-bg` the background at 55%, `--edge-hover` gold at 32%. Fixed overlays: `--card-sheen` white at 4%, `--tile` white at 3.5%, `--track` white at 7%. Three aliases exist for older rules: `--glass` is `--card`, `--edge` is `--card-edge`, `--sheen` is `--card-sheen`; use the long names in a new app.

### Text

| Token | Value | Use |
|---|---|---|
| `--text` | `#F1EADB` | Primary text, warm ivory (never pure white). |
| `--muted` | `#A5A9C6` | Secondary text. |
| `--label` | `#8E93B5` | Small labels; at least 4.5:1 on a card. |
| `--nav-text` | `#B9BCD6` | Navigation entries and list names. |
| `--text-soft` | `#CFD1E6` | Softer body text. |

### Accent

| Token | Value | Use |
|---|---|---|
| `--accent` | `#E3B866` | The one accent: warm gold. Buttons, active navigation, focus, the gauge arc, switches that are on. |
| `--accent-text` | `#F4DBA6` | Gold used as text on dark. |
| `--on-accent` | `#1A1530` | Text on a gold fill (dark indigo). |

### Part colours

Each part of the computer owns a colour, used for its label, ring and lines; the lighter `-text` tint is for small text.

| Token | Value | Meaning |
|---|---|---|
| `--c1` | `#E3B866` | Processor, gold. |
| `--c1-text` | `#E9C47D` | Text tint. |
| `--c2` | `#A9A6FF` | Graphics, lavender. Also the colour of faint lines and borders. |
| `--c2-text` | `#BDBAFF` | Text tint. |
| `--c3` | `#6FD6B0` | Memory, teal green. Also "cool / healthy". |
| `--c3-text` | `#8FE3C4` | Text tint. |
| `--c4` | `#E59AAE` | Drives, rose. Also "danger". |
| `--c4-text` | `#F2AAB7` | Text tint. |
| `--c5` | `#8fd0ff` | Fifth series colour, pale sky blue (charts). |
| `--c6` | `#6abfbf` | Sixth series colour, deep teal (charts). |

The six together are the chart palette, in order. An app with other kinds of things should keep the order gold, lavender, teal, rose, blue, teal and rename the meanings.

### State colours (calm, warm, hot, alarm)

| Token | Value | Meaning |
|---|---|---|
| `--c3` | `#6FD6B0` | Cool or healthy (`tone-cool`). |
| `--c1` | `#E3B866` | Warm, worth noticing (`tone-warm`). |
| `--hot` | `#E8909F` | Hot (`tone-hot`), soft rose. |
| `--warn` | `#f2a65a` | Warning, amber (logo and banners). |
| `--alarm` | `#f2646a` | Alarm, red (`tone-alarm`). Rare. |
| `--danger` | `var(--c4)` | Destructive buttons and error boxes: rose, not red. |

A state is shown as a **tone**: set `--tone` and `--tone-text` and let a chip, tile or bar read them. A chip is the tone at 14% as its fill with the tone's text tint on top; a tile with a tone is the tone at 8%. Always add a word ("Hot", "Warm", "Healthy"), never colour alone.

## 3. Typefaces and sizes

| Role | Font | Fallbacks | Weight |
|---|---|---|---|
| Titles and card headings (`--font-serif`) | Cormorant Garamond | Cormorant, DM Serif Display, Georgia, serif | 600 (`--serif-weight`) |
| Everything else (`--font-sans`) | Manrope | DM Sans, system-ui, sans-serif | 400 to 700 |
| Commands and logs (`--font-mono`) | the system monospace | DM Mono | 400 |

Numbers use **tabular figures** (`font-variant-numeric: tabular-nums`) so live values do not jitter.

Where the fonts live: they are **not in the repository** (no font files or font licence file are bundled). The README names the two fonts and the installer prints a note when either is missing; both are open fonts from Google Fonts, normally licensed under the SIL Open Font License, but check the licence of the copy you ship. A new app must bundle or document them the same way.

Size scale (base 14px, every size multiplied by `--fs`, which is 1, then 1.1 from 1700px wide and 1.22 from 2200px wide):

| Use | Size |
|---|---|
| Page title (serif) | 36px, or 42px on the Overview |
| Card title (serif) | 26px (Overview) or 18px (panel heading, in gold) |
| Brand word (serif) | 28px |
| Gauge value | 30px, with a 15px unit |
| Stat value | 15px, semi-bold |
| Body | 14px |
| Secondary line | 13px, `--muted` |
| Small text, hints | 11.5 to 12.5px |
| Caps label | 11 to 12px, bold, 0.12 to 0.14em letter spacing, uppercase, `--label` |

## 4. Spacing and corners

- Page padding `--pad`: 18px growing to 40px with the window (`clamp(18px, 2.8vw, 40px)`).
- Content width capped at `--page-max` 3600px, centred.
- **Very wide windows**: a list never becomes one row across the whole screen, with the name at one end and its button at the other. From 2200px, cards and rows run in columns of at least 900px (advice, what changed, logs, news beside updates, the games' sky beside their list); from 2800px the dense tables do too (Busy now, network, big files, duplicates). Columns fill row by row, or one whole list after the other, so the Tab key goes the way the eye reads. A few cards next to empty sky are fine; a stretched card is not.
- Gap between cards: 20px (14 to 12px on short windows). Gap between sections: 24px.
- Card padding: 18px 20px; large cards 20 to 22px by 22 to 24px.
- Sidebar: 220px wide; entries 44px tall with 12px side padding, 12px between icon and text.

Corner radii, from large to small:

| Radius | Where |
|---|---|
| 999px (full pill) | chips, tags, the switch, the status pill, round buttons |
| 18px | cards (`.panel`) |
| 16px | the mini window |
| 14px | dialogs, big list boxes, side tiles |
| 12px | tiles, navigation entries, segmented control, icon buttons |
| 10px | menus, search box |
| 8px | buttons, inputs, code boxes, list rows |
| 4px | bars and meters (half their height) |

## 5. Cards and surfaces

The recipe for a card (`.panel`):

1. Fill `--card`: the panel colour at 66% opacity, so the sky shows through softly.
2. 1px border `--card-edge`: 10% lavender. On hover or keyboard focus raise it to `--edge-hover`, gold at 32%.
3. Radius 18px, padding 18px 20px.
4. A faint top highlight (`--card-sheen`, white at 4%) as an inset 1px shadow on floating things.
5. Cards that stand in front of other cards use the solid `--panel`: menus with a `--line` border and a soft shadow of the background colour (`0 6px 22px`), tooltips and the constellation's hover card with a `--divider` border. Dialogs are a little different and are described in section 17.
6. On hover every card also brightens its border (step 2) and gains a faint gold edge glow, `0 0 22px -10px` of `--accent` at 45%, as a 0.3s transition that runs once.

Inside a card, tiles use `--tile` (white at 3.5%) with 12px corners; a divider is a 1px `--divider` line. The sidebar uses `--nav-bg` (background at 55%) with a divider on its edge; in a window under 800px wide it is a 56px strip of icons that shows a name beside the icon on hover and keyboard focus. Dialogs dim the window with the background colour at 62%.

An app without a sky: use a solid `--panel` fill instead of the translucent card and keep everything else.

## 6. Controls

**Buttons.** Outlined, never filled by default: transparent fill, 1px gold border, gold text, 8px corners, padding 7px 16px. Hover adds gold at 14% as fill. Disabled is 45% opacity. The destructive variant swaps gold for `--danger` (rose), with a 16% rose hover. The one filled button is the call to action in a pill (`--accent` fill, `--on-accent` text, bold, 34px tall). Tiny buttons: padding 1px 8px, 11px text, 6px corners.

**Chips and tags.** Pill shape, 12px semi-bold text, 4px 10px padding. A status chip is a tone fill at 14% with the tone text tint. A plain tag has a 1px `--line` border and `--muted` text.

**Segmented control** (choose one): a 12px-rounded track (text at 4%, divider border, 4px padding), buttons 36px tall with 9px corners; the chosen one is lavender at 18% with `--text` and a heavier weight.

**Switch.** A 36 by 20px pill with a 1px `--line` border and `--muted` at 18% fill, and a 14px round knob in `--muted`. On: gold at 30% fill, gold border, gold knob moved 16px right. 0.2s transition. Focus shows a 2px gold outline, 2px away.

**Inputs.** `--panel` fill, 1px `--line` border, 8px corners, 6px 10px padding, `--text`. Focus: the border turns gold, no glow. Search fields use 10px corners. Checkboxes and ranges take the gold accent (`accent-color`).

**Focus.** Every focusable thing shows a 2px outline in the accent (gold at 70%), or in the part colour for part cards. Never remove it.

**Navigation entry.** 44px tall, 12px corners, `--nav-text`. Hover: text colour with a 5% tint. Active: gold gradient (18% fading to 4%), `--accent-text`, semi-bold, a 1px inset gold ring at 22%. A count badge is a gold pill with `--on-accent` text.

**Meters and bars.** 7 to 8px tall (4 to 6px for small ones), `--track` background, fill gold (a gradient from gold mixed with the background to gold) or the part colour; a warning bar mixes rose into gold.

## 7. Icons

Line icons, 18px, drawn on a 24-unit grid: no fill, `currentColor` stroke, stroke width 1.8, round caps and joins. They take the colour of the text around them, so they change with hover and active states. No two-tone, no filled glyphs, no emoji.

## 8. The mark: the moon dial

The logo is a small gauge: a **crescent moon** inside a ring drawn three-quarters of the way round (starting at 135 degrees, sweeping 270, so the gap sits at the bottom), with a small round dot where the ring ends and a faint halo behind the dot.

- Drawn on a 48 by 48 grid: ring radius 18.5, stroke 3.4 with round caps; crescent is a disc of radius 10.6 with a radius 9.2 disc taken away, offset up and right (4.9, -3.6); dot radius 2.5, halo radius 4.6 at 22% opacity.
- Ring track: lavender at 16%. Ring and moon follow the state: gold when all is well, amber (`--warn`) when something is worth a look, red (`--alarm`) for an alert. The moon fills with ivory warmed 12% toward gold. The dot is lavender, or red on alarm.
- On opening, the ring draws itself once (1.2s), the dot pops in, then it stays still.
- The sums are in `renderer/js/lib/mark.js` (pure functions, the SVG is built from them) and the app icon sources are `packaging/icons/lunaris.svg` and `tray.svg`. Copy those for a sister app and change the inside of the ring: keep the three-quarter ring, the dot and the state colours; that is what makes it family.
- Beside the mark, the word is set in the serif at 28px with 0.02em letter spacing.

## 9. The dial

The gauge is the signature shape: a thin ring on an instrument, with the reading in the middle.

- Drawn in SVG, `viewBox` square. Small dials (mini window, lists): box 92, radius 38, stroke 7, number 20px. Overview dials: box 116, radius 48, stroke 9, number 30px semi-bold with a 15px unit in `--muted`.
- Track: full circle in `--track`. Arc: the part colour (`--dial-colour`, default `--accent`), round caps, starting at the top (the circle is rotated -90 degrees) and running clockwise. Value 0 to 100.
- A **still glow** sits under the arc: two wider copies of the arc (stroke +4 and +9 units) at 13% and 6% opacity (Overview: 16% and 7%). Past "worth a look" the glow turns `--warn` and rises to 20% and 9%; past "not good" it turns `--alarm` and the inner stroke rises to 26%. No blur filter and no pulse: a filter is repainted on the processor, and the glow is just two more strokes.
- The number is two parts, the figure and the unit ("66" and "%"), so the unit can be smaller. Figures are tabular.
- **Centring the number: `dy` of 0.36em, not `dominant-baseline`.** The text sits at the ring's centre `(c, c)` with `text-anchor: middle`, and its baseline is dropped by `dy = 0.36em`, which is half the height of a digit in the app's typeface (so a digit is about 0.72em tall in Manrope). `dominant-baseline: central` is not used because WebKitGTK puts it too high when one text holds spans of two sizes (the big figure and the small unit), so the number looked lifted off the middle. `em` here is the font size of the text element (30px gives 10.8px).
- Motion: only the first draw moves. The arc sweeps from empty over 0.9s with `--ease-out` and the figure counts up over the same time (ease-out cubic, whole numbers). Every later reading writes the arc at once, and nothing is written if the value did not change. With Reduce motion there is no sweep and no count.
- **In Qt/QML**: draw the track and arc on one `Canvas`/`Shape` (`ShapePath` with `PathAngleArc`, start -90, round `capStyle`); put the two glow arcs under it as `Shape` strokes with the same alpha. Centre the figure with its own `Text` using `anchors.centerIn` and shift it down by half a digit's height measured once with `FontMetrics` (`tightBoundingRect("0").height / 2`) instead of trusting `verticalAlignment`, because font ascent and descent are not centred on the digits. Animate the arc angle once with `NumberAnimation` (900 ms, `Easing.OutCubic` is close to `--ease-out`) and set it directly afterwards. **In GTK**: a `Gtk.DrawingArea` with Cairo (`arc`, `set_line_cap(ROUND)`), draw the digits with Pango and centre on the digit height, not the line box; run one tick callback for the first sweep and none afterwards.

## 10. The sky

**The living sky is part of the theme, not an extra.** Every app in this look gets the moving sky by default: the crescent, the drifting aurora, the twinkling stars, the odd shooting star and the pointer shift. The owner has had to ask for it again on each restyle that shipped a still background, so treat a still sky as an exception that needs a reason (see "When a still sky is allowed" below), and say so in your proposal if you plan one.

Behind the pages, a canvas draws a moonlit sky. It is built from layers so as few pixels as possible change:

1. **Still layer**: the deep night gradient, the lavender glow, the moon with its halo, a horizon haze in rose, and the far stars. Drawn only on resize, theme change and style change. A mood or tint change draws the new still sky **once** into a second canvas, and the compositor fades it in over four seconds (it is never repainted step by step).
2. **Aurora**: three soft ribbons across the top half of the window (the top 52% of the height), on a tiny canvas (320 by 144) that the compositor stretches, so it is blurred for free. Each ribbon is a one-pixel-wide colour profile (a bright soft lower edge, a long fade upwards) swept along a slowly moving wavy line, with faint vertical rays. There are **two copies** of the canvas that cross-fade without end (one 1.4 s period: the upper copy fades in a straight line, the lower one on a curve that keeps the light even). A new frame is drawn into whichever copy is fully transparent, for the moment it will be fully shown, about 1.4 frames a second; the ribbons move only a few pixels a second, so the fade between two frames reads as their motion.
3. **Stars**: a middle and a near layer, drawn once. About 25 stars twinkle: each is its **own small element**, painted once, whose opacity two endless compositor animations wave (one per wave of its twinkle, eased in and out; the compositor multiplies them). The pointer shifts the layers by 9 and 16px with a CSS transform, written once per animation frame while it eases (the far layer, 4px, is part of the still sky and stays put).
4. **Shooting star**: one every 40 to 90 seconds, lasting 0.7 to 1.3 seconds, on a small canvas that exists only along its path, drawn on every animation frame while it crosses. The path starts high, falls at 14 to 32 degrees, and never crosses the middle of the page or the moon.

**Interpolated, never stepped.** Anything that moves on its own is an opacity or transform animation that the compositor runs on every screen refresh; the script only draws the odd frame underneath it. A canvas redrawn a few times a second reads as a flicker or a "14 fps" stutter, however little it moves, so do not animate by redrawing at a low rate. Moving at all costs the compositor one full frame per refresh (measured: about 6% of a core at 3400px wide with the sky moving, the same for one moving dot as for fifty; under 2% with it still). By default the sky **keeps moving whenever the window shows**, focused or not: on two screens Lunaris is often in view while you work elsewhere, and a frozen sky reads as a broken one. Holding it still while another window has the focus is an **option** (Settings, Look and motion: "Keep the sky moving when Lunaris is in the background", on by default); when off, every sky animation is paused where it is and carries on from the same place when the focus comes back. While the window is hidden or minimised, with Reduce motion and in the Still style, nothing moves at all.

**60 frames a second is the ceiling on NVIDIA today.** WebKitGTK cannot read the screen's refresh signal with the NVIDIA driver and falls back to a timer fixed at 60 Hz (`webkit://gpu` shows "VBlank type: Timer, 60Hz"), whatever the screen runs at; no environment variable or setting changes it (turning off the DMA-BUF renderer gives about 100 fps but costs a third of a core: not used). So motion must reach a steady 60 with even frame pacing. Lunaris switches off WebKit's own "near 60 fps" preference for its windows, so it follows a faster screen as soon as the engine can.

Stars come from a fixed seed, so the sky is the same every launch and a resize stretches it instead of reshuffling it. Their places are fractions of the window. Three depths (far: many, small, dim; near: few, larger, brighter), about a third lie along a faint diagonal band, 78% are ivory and the rest lavender, blue-white or gold; every third near star carries a four-point glint. None draws behind the moon's disc, and fewer in its glow and in the horizon haze.

### The six sky styles

One renderer, its layers switched by a record (Settings, Look and motion, Sky). An unknown or missing name is Glass, and so is a saved Aurora or Lake that nobody picked: every settings file names a sky, and those two were the defaults of earlier versions. A pick is marked (`sky_chosen`) and stays.

| Style | What it draws | Runs |
|---|---|---|
| Glass (default) | No sky at all: the window itself is one pane of dark glass, see below. A quiet northern light and about 30 small stars behind it. | the light, 12 pictures a second |
| Lake | The painted night below, in place of the still sky, the ribbons and the drawn moon; 260 of the sky's own stars, twinkle, shooting star, pointer shift. | the painting's own movements, twinkle, shooting star, parallax |
| Aurora | Everything above: ribbons, 220 stars, twinkle, shooting star, pointer parallax. | twinkle, aurora, shooting star, parallax |
| Clear starfield | No ribbons (their canvas is hidden), 420 stars, shooting star and parallax. | twinkle, shooting star, parallax |
| Soft nebula | Two still clouds of colour painted into the still layer (one up and left of the page in lavender, one low on the right in sky blue, each a few overlapping stretched puffs at 3.5 to 7.5% alpha, seeded, kept away from the moon); 220 stars; only the stars twinkle. No ribbons, no shooting star, no parallax. | twinkle only |
| Still | One quiet frame (the aurora frozen at one moment), 220 stars, nothing moves. | nothing: no timer and no animation frame |

Reduce motion and a hidden window have the same effect as Still: no loop, and one frame drawn. What is drawn does not change, only what runs. The sky frame to show is named by style, tint, theme and window size; if the window is hidden when something changes, the change waits and the wanted frame is drawn when the window shows again.

### The glass

The window is see-through. What lies behind it, the wallpaper blurred by the desktop, shines through one pane of dark glass, and a northern light moves slowly behind it along the top. The light follows the computer: low and calm at rest, higher and brighter when it is busy. With something worth a look one of its curtains gets a rose foot, with an alert all of it turns rose.

- **Recipe, pane.** On `body`: a soft blue glow at the top right (20%), over the ground colour at 80% above and 90% below. The ground colour is a deep blue between the theme's and black, or the desktop's own night if it keeps one. A hair of light along the upper edge. Cards are not panes of their own: a breath of lavender (6%), no edge, no shadow; between columns a line at 5%. Small words are a step lighter than on the painted skies.
- **Recipe, light.** `renderer/js/glass/`, a folder of its own that knows nothing of Lunaris: `glass-model.js` (three curtains, stars, sparks, lamps, all tested in node) and `glass.js` (the layer). It can also show embers or the colours of lamps; other apps use those.
- **Rule, words.** The light is capped at 44% strength wherever it is, softly, so that the page's own text keeps at least 3.6:1 before the brightest spot with a white window behind the pane, and far more over a wallpaper.
- **Rule, cost.** One small soft canvas (a few hundred pixels wide, stretched) drawn 12 times a second, and small elements for the stars; no endless compositor animation, which would make the whole window be put together at the screen's full rate. Measured in this web view at 2000 by 1300 on a 144 Hz screen: 8% of one core, the lake 20%, a still picture 4%.
- **Rule, desktop.** Blur is the desktop's work. On Hyprland give the window `opacity 1.0 override` (a dimmed window makes words dull) and `xray` (the glass then shows the wallpaper, not the page behind). Where nothing blurs, what is behind shows through sharp but dark; pick another sky if that disturbs.

**In another toolkit**: a window with an alpha channel, the pane as a plain gradient, the light as one small texture drawn 12 times a second and stretched with smooth filtering.

### The lake

A painted night by the water, the same scene as the desktop shell's wallpaper and menus: the horizon low, a crescent behind a branch of blossoms in the upper right corner, far hills, northern light, the moon's path on the water, banks of water lilies in the lower corners, now and then a petal. It is a folder of its own, `renderer/js/lake/`, that knows nothing of Lunaris: 17 pictures, `lake-model.js` (places, movement, dimming, all tested in node) and `lake.js` (the layers). Its first lines say how another app takes it in; in Lunaris that is a few lines in `sky.js`.

- **Recipe.** Lengths are counted in heights of the scene, never in shares of the width, so nothing is ever stretched: a wide window shows more water, an upright one more sky and more lake. The moon stands so that its lit side is in the margin at the right of the cards. A veil of the night's own colour (30%) lies over everything, painted into each layer.
- **Rule, cost.** A picture is drawn once per window size on a canvas of its own and never again; the compositor does all the moving (opacity and transform, fifteen endless animations). Soft things (northern light, clouds, moon path) stay as small as their pictures and are stretched. No filter, no blend mode, no script between two movements.
- **Rule, pace.** Everything is slow: the northern light passes from one picture to the next in 90 seconds, the branch sways a third of a degree in 13, the lilies rise by two pixels in 11, one repeat of the clouds takes 25 minutes, a petal falls for 18 seconds and one comes about every half minute. It rests exactly when the sky rests, and goes on from the same place.
- **Rule, words.** Where words stand the scene is dimmed, more where the painting is bright (24% on the dark sky, 42% on the light over the horizon, 80% on blossoms and lilies), with a fade of 60px round it. `renderer/js/lib/reading.js` measures where that is: the menu, the words of the page's head, the cards down to their last line, and once a page is scrolled everything up to the window's upper edge. So a short page shows the whole lake below it and a long one stays calm. A night of Selene's that is lighter than the own one is dimmed more, by how light its pictures are (`quietFor` in `lake-model.js`). Words on the branch itself (at the right of a page's head) have a darker plate. Measured on every page, in two window shapes: all words in use keep 4.5 to 1 against the brightest spot behind them.
- **The foot of the menu** is open to the lilies, below its last entry; "Uptime" has a plate.
- **Moods and hours.** Warm turns the northern light rose under lavender, an alert magenta, and the moon gets a little of the mood's glow. There is no gold in this sky: on blue paint gold light turns brown. Dawn, day and dusk are light behind the hills in the tints' own haze.
- **The desktop's colours.** If the shell keeps a night of its own (a folder `night/` beside its settings: the same 17 names as WebP files, and `night.json` with the colours `top`, `low` and `haze`), its pictures take the place of the app's. The backend reads them (`night.rs`: all of them or none, only these names, whole WebP files, under 2 MB each) and hands them over as `data:` addresses, so the window's content rules stay as strict as they were. Another night crosses over in four seconds.
- **Still.** With Reduce motion the same picture stands still.

**In another toolkit**: put each picture on its own item, once, at its size on screen; animate only opacity and position with the toolkit's own animators; take the places and times from `lake-model.js`.

### The moon

In the four drawn styles: always the **same clear waxing crescent**, whatever the real moon is doing (near a real new moon the true phase was a hairline). It is a fixed age of 0.14 of the cycle, about 18% lit, lit from the right and tilted a little downward (0.28 rad), like an evening crescent. It is shaped as a sphere (Lommel-Seeliger shading, so the rim is as bright as the middle), with faint darker seas and fine grain, and a little **earthshine** on the dark part in blue-lavender. It is rendered once per size into a sprite, so the moon costs nothing per frame. Its place: top right of the page area, radius 7.5% of the smaller of the page width and 1.5 times the height, between 52 and 180px. The **halo** is a radial glow of 3.4 radii around the lit part, stronger the more is lit and never gone.

### Moods

Moods recolour the aurora, glow and halo and ease between each other over four seconds (ease-in-out):

| Mood | When | Look |
|---|---|---|
| Calm | nothing needs attention | teal and lavender ribbons, pale lavender halo |
| Warm | something is worth a look, or the processor or main graphics card reads Hot (80 degrees and up) | the main ribbon turns gold-amber to peach, a warm ivory halo at 1.7 times strength; the other ribbons stay lavender |
| Alert | an alert is active at its "not good" level | rose and magenta ribbons, a faintly rose glow and halo |

Heat has to hold before the sky follows: 10 seconds to warm, 30 to cool. The sky never goes alert from heat alone, only from a real alert. Colours are swapped, never mixed across (gold mixed into lavender gives grey), and every warm colour is pushed away from grey so it reads clean gold and never brown.

### Time-of-day tints

With "Follow the time of day" on (the default), the still layer is tinted by the local clock. No location is used, only fixed times; each change takes an hour, half an hour either side of its time (smoothstep). The four tints are weights that add up to 1:

| Tint | Clock | Background | Glow round the moon | Horizon haze | Aurora |
|---|---|---|---|---|---|
| Deep night | 20:30 to 05:00 | `#0B0E20`, the base sky | `#8476E6` | rose-lavender `#B98AC7`, strength 1, starts at 62% of the height | 100% |
| Dawn | full 06:00 to 07:30 (changes at 05:30 and 08:00) | `#131325` (3.5% rose in) | `#977DDB` | pale rose `#DD97BE`, strength 1.35, starts at 46% | 80% |
| Day | full 08:30 to 16:30 (changes at 08:00 and 17:00) | `#12182B` (5% sky blue in): a slightly lighter, bluer night | `#878DEC` | blue-lavender `#A6AAE0`, strength 1.2, starts at 56% | 70% |
| Dusk | full 17:30 to 19:30 (changes at 17:00 and 20:00) | `#101224` (2.5% rose in) | `#957CDC` | amber `#F6AF6A`, strength 1.4, starts at 44% | 90% |

The values above are what the palette gives with the default tokens; they are computed from `--bg`, `--bg-glow`, `--bg-glow-2`, `--c2`, `--c3`, `--c4`, `--c5`, `--c6` and `--accent`, so a new palette flows through.

Rules:
- **The window always stays dark.** Day is not a light theme: it is night nudged 5% toward blue, and the brightest point of the still sky stays under a relative luminance of 0.045 (at most 0.022 above deep night) in every tint and mood, so ivory text keeps at least 9:1 and muted text 4.5:1 on any card. A test (`sky-looks.test.mjs`) walks the whole day in 15-minute steps to prove it. Keep the same ceiling in any app that copies the idea.
- **The mood wins.** The tint fades out as the mood rises towards warm and is gone from warm on, so a warning looks the same at any hour. Deep night moves nothing, so with the setting off the sky is exactly the base sky.
- **Cost:** the tint is applied at most once every ten minutes, by one timer that exists only while the window shows, and again when the window comes back. If no weight moved by a hundredth, nothing is redrawn.

### When a still sky is allowed

Only in these cases, and the moving sky stays the default everywhere else:

- **Reduce motion is on** (the app's switch or the system's): one still frame.
- **The window is hidden or unfocused**: stop when hidden; keep moving when unfocused but in view (a choice to hold still in the background is offered, off by default), as Lunaris does.
- **The app is doing delicate work** where a stutter would matter (Galaxy Flash stops the motion on its download and flash steps and moves only on the quiet ones).
- **The toolkit truly cannot afford it** after measuring, or the owner asked for a still one. Say so in the proposal; do not decide it silently.
- **Places that are not a window background**: small swatches, previews, a mini window.

What "the moving sky" means, so nothing is left out: (1) the fixed visible crescent with its halo, (2) the aurora ribbons drifting (in the lake: the painted northern light), (3) about 25 stars twinkling, (4) a shooting star every 40 to 90 seconds, (5) the stars shifting a few pixels with the pointer. Moonport (web), Galaxy Flash (QML) and the Steam theme each carry a port to copy from before writing a new one.

The still recipe, for those cases: a still vertical gradient from `--bg` at the top to `--bg` mixed 15% toward `--bg-glow` at the bottom, one radial lavender glow low on the page (`--bg-glow` at about 20%), a few dozen tiny stars as a repeated background image (1 to 2px dots, 30 to 80% opacity, no animation), and, if you like, a still crescent. Cards stay translucent over it. That keeps the look with no running cost. The Settings picker uses exactly this recipe for its swatches (a few radial-gradient dots and one diagonal band), so the CSS in the `.sky-swatch-*` rules is a copyable still sky.

**In Qt/QML**: the still layer is a `Rectangle` with a `gradient`, a few `RadialGradient`s (QtQuick.Effects or `ShaderEffect`) and a `Canvas`/`Image` of stars rendered once into a texture; the aurora is one small `ShaderEffect` or a low-resolution texture scaled up with `smooth: true` (the same "tiny canvas, stretched" trick), drawn a frame or so a second into two textures that an `OpacityAnimator` cross-fades without end (never a `Timer` that swaps frames at 4 Hz: that steps). Twinkle only a few dozen stars, each on its own small item with an `OpacityAnimator` (render thread). Set `visible: false` and stop the animators when the window is hidden; pause them when `Qt.application.state` is not active only if the owner turned background motion off. **In GTK**: one `Gtk.DrawingArea` for the still layer, rendered once into a `cairo.ImageSurface` and re-drawn only on resize, theme or tint change; the aurora as two small scaled-up textures (`Gtk.Picture`) whose opacity a tick callback (`gtk_widget_add_tick_callback`) cross-fades on every frame, a new frame drawn into the hidden one about once a second; removed on `unmap`.

## 11. Motion

- Animate **only opacity and transform** (and colour fades on small things). Never animate layout, width, blur or box-shadow in loops. (The one box-shadow change is a 0.3s edge transition when a card is hovered; it runs once, not in a loop.)
- One easing curve, `--ease-out`: `cubic-bezier(.2, .7, .2, 1)`. Small state changes take 0.2s; page turns 0.16 to 0.22s; the first sweep of a gauge 0.9s; the logo draw 1.2s; mood changes 4s.
- Numbers: a dial counts up over 0.9s on first draw (ease-out cubic, whole numbers); other readings roll for 0.3s (section 12). Later dial updates just change.
- Only the **first** draw of a gauge sweeps. After that, readings move the arc at once.
- No endless animation on controls. The only things that move on their own are the sky's slow twinkle, aurora and the odd shooting star.
- **Interpolated by the compositor, never stepped.** Everything that moves runs on every screen refresh: CSS or Web Animations on opacity and transform, or one write per animation frame (`requestAnimationFrame`). Never a timer that moves something 4, 8 or 30 times a second: on a 60 or 144 Hz screen that reads as stutter. If a picture has to be redrawn by script, redraw it rarely and let the compositor cross-fade between drawings (section 10).
- **Reduce motion**: a class `reduce-motion` on the root. When set, all animation and transition is switched off (`animation: none; transition: none` on everything) and the sky draws one still frame. Without a saved choice, follow the system preference (`prefers-reduced-motion`).
- **Nothing runs while hidden**: when the window is hidden or minimised, animations are paused (`animation-play-state: paused`) and polling and sky drawing stop. Resume on show. Rolling numbers and the pointer glow also stop when another window has the focus; the sky keeps moving while the window shows (unless its background-motion switch is off, then it pauses where it is).
- **Cost is a feature.** Where the web view rasters on the processor, every changed pixel is uploaded and composited again under the translucent cards. So: no backdrop blur (it re-blurs every card on every frame; 60 fps fell to 30), no CSS filters, no shadows that move. Moving things are their own compositor layers (`will-change: transform`), drawn once and moved, and a live reading is written only when its text changed. Cards that update often use `contain: layout paint` so a change repaints that card alone.
- **In Qt/QML**: keep animations to `opacity`, `x`/`y`, `scale` and `rotation` (they run on the render thread); avoid animating `width`/`height` inside layouts, and no `layer.effect` blur or `DropShadow` on live content. Honour a single `reduceMotion` property that sets every `Behavior`/`Animation` to `enabled: false` or `duration: 0`. **In GTK**: use `Adw.Animation` or a CSS transition on opacity/transform-like properties only, check `Gtk.Settings:gtk-enable-animations` as the system fallback, and stop `GLib` timers on `unmap`.

## 12. Page turns and rolling numbers

### Page turns

When the owner changes page (not when a page refreshes its readings):

- The page container fades in and rises 6px over 160ms (`page-in`, `--ease-out`).
- Then the cards arrive one after another: each **outermost** card (panel, drive card, snapshot cell, graph, log list, fold, banner) fades in and rises 10px over 220ms with `animation-fill-mode: backwards`, **40ms after the one before** (the delay is `index * 40ms`). Only the **first eight** take part; the ninth and later are simply there, and the watcher stops. A card inside a card moves with its parent. Cards on screen now and those that appear in the next 0.9 seconds (pages that fill in after reading) take part; anything built later (a new live reading) appears at once. Cards in dialogs never take part.
- Only opacity and transform change. When the animation ends the class and the delay are removed, so nothing is left running.
- Reduce motion: no page-in and no arrival.
- **In Qt/QML**: a `Repeater` over the cards whose delegate runs a `SequentialAnimation` (`PauseAnimation { duration: index * 40 }` then a parallel `NumberAnimation` on `opacity` 0 to 1 and `y` +10 to 0, 220 ms, `Easing.OutCubic`), for `index < 8` only; later delegates start at `opacity: 1`. Trigger it from the page's `StackView` transition, not from data refreshes. **In GTK**: `Adw.TimedAnimation` (220 ms, `EASE_OUT_CUBIC`) on each card's opacity, started from `GLib.timeout_add(i * 40)` for the first eight.

### Rolling numbers

A reading on the Overview (watts, temperatures, clock speeds, small stats) **steps** to its new value over 300ms in at most 18 writes, one per frame at 60 a second (12 steps fell on one or two frames unevenly), easing out (cubic), and the last write is exactly the new text. The numbers are tabular so the width holds still.

A number rolls when:
- it shows for the first time (a page turn): it rolls up from zero (a zero reading does not roll); or
- it later changes by **at least 3 units or at least 5%** of the old value.

A number is written at once (no roll) when:
- the change is smaller (54 to 55 degrees, 4.91 to 4.92 GHz: everyday jitter), so a live sample costs no more renders than before;
- the new text is not the same kind of reading as the old (another unit, prefix or number of decimals);
- the text holds more than one number or grouped digits ("1,234 MB", "12 of 30"), or would not print back exactly;
- Reduce motion is on, the window is hidden, or another window has the focus (a running roll then ends on its final text).

One animation-frame callback advances every running roll (one write per reading per frame), nothing is scheduled when nothing rolls, and a newer value cancels a roll cleanly and starts from what is shown. The dial's own count-up (0.9s, whole numbers) is separate and happens once.

**In Qt/QML**: one `NumberAnimation` per reading would be 300 ms of binding churn; use a single `Timer` (or `FrameAnimation`) shared by all readings that updates a `displayValue` property, and gate it with the same two rules (3 units or 5%, first appearance). Format with a fixed number of decimals so the width does not change and set `font.features: { "tnum": 1 }` (or a monospaced-digit font). **In GTK**: `Gtk.Label` with `Pango` `font-features: "tnum"` (CSS `font-variant-numeric: tabular-nums`) and one `add_tick_callback` that writes the labels.

## 13. The glow under the pointer

On small and medium cards, a soft light follows the pointer. It costs almost nothing because of how it is built:

- **One light for the whole app**, not one per card: a 280 by 280px element with a radial gradient (`--accent` at 10% in the middle, `--c2` at 4% at 62%, then clear), painted once. It sits inside **one clip element** (`inset: 0`, the card's own radius, `overflow: hidden`) behind the card's content (`z-index: -1` inside the card's own stacking context, `isolation: isolate`), so it never covers text and is cut to the rounded shape.
- It is **moved, never repainted**: the only thing that changes is `transform: translate3d(x, y, 0)` on a layer of its own (`will-change: transform`), so following the pointer is a compositor move and the card is never repainted. No blur, no shadow, no filter.
- The clip is moved into the hovered card on the first move (one DOM move), the position is rounded to whole pixels, and a move that gives the same transform writes nothing.
- One delegated `pointermove` listener on the document; the light moves **once per animation frame** with the last pointer position (no timer, so it glides at the screen's rate), and nothing at all while the pointer is still.
- It goes out when the pointer leaves the window, when the page scrolls under a still pointer, when the window is hidden, on touch input and on hover-less screens, with Reduce motion, and inside dialogs.

**Which cards get it**: small and medium cards that the pointer rests on for a moment: the Overview's gauge cards, its small stat tiles and the updates tile, the Storage drive cards, and the snapshot cells. A card opts in with the class `glow`.

**Which never do**: big or busy cards: charts and history graphs, canvases and the sky panels, tables (Busy now), long lists (logs, the startup folds, the app list), the constellation panel, dialogs, menus, the sidebar and the mini window. A glow that crosses a lot of changing content makes the eye work and, on a processor-rastered view, costs a repaint.

Every card, glowing or not, also brightens its border to `--edge-hover` and adds a faint gold shadow (`0 0 22px -10px`, `--accent` at 45%) on hover, a 0.3s transition that runs once.

**In Qt/QML**: one shared `Item` with a `RadialGradient` (or a pre-rendered gradient `Image`), reparented to the hovered card's clipped container and moved with `x`/`y` (these are cheap; do not use `layer.enabled` or a `ShaderEffect` blur), driven by a `HoverHandler` and moved once per frame (a `FrameAnimation`), not by a timer. Turn it off with `enabled: false` under reduce motion or when `Qt.application.state !== Qt.ApplicationActive`. **In GTK**: a single `Gtk.Overlay` child with a Cairo-drawn radial gradient cached in a `Gdk.Texture`, moved by `Gtk.Fixed.move` or a `Gsk` translate transform from a `Gtk.EventControllerMotion`, applied once per frame in a tick callback.

## 14. The moon view of the mini window

The mini window is a small floating card (corner radius 16px, `--panel` at 94%, `--edge` border, a 3px bar along the top edge in the state colour). It can show **four small dials** (processor, graphics, memory, drive, 64px, each with a 10.5px caps name) or, chosen from its right-click menu ("Show as: Moon / Four dials"), **one moon**. The choice is saved first; if the save is refused the old view stays, its tick stays in the menu, and a short note (10.5px, on the background at 85%) says so along the bottom.

The moon is an 84px drawing on a 100-unit grid, a disc of radius 40, built of four parts:

| Part | Look | Meaning |
|---|---|---|
| Faint ring | the rim colour at 12% opacity, stroke 6 | a still halo; takes the state colour |
| Dark disc | `--c2` at 12% over `--bg` at 55% | the whole moon, always there |
| **Lit part** | ivory warmed 12% toward gold (the logo's moon colour) | **processor load**: the lit share of the disc is the load. 0% is no light, 50% is a half moon with a straight edge, 100% a full disc. Lit from the right, like the sky's crescent: a crescent below 50%, gibbous above. The lit area is exactly the load. |
| **Rim** | 2px line in the state colour | **the worst state of any part with an alert limit** (processor, graphics, memory, main drive, and drive heat): calm is gold at 45%, then `--warn` amber, then `--alarm` red; the same colour as the top bar and the mark. Fades 0.6s. |

Under the moon: the **hottest temperature of any part** in 17px semi-bold tabular figures, and the **name of that part** in 10.5px caps `--muted` ("Processor", "Graphics card", "Memory", "Drive"). With no temperature known: a dash and "No temperature". The screen-reader label says the same in words ("Processor 42% busy. Hottest: Graphics card, 61 °C.").

**The unknown state.** When the processor's load is not available, the moon is **not** drawn as 0% (that would say "idle", which is a claim). It becomes a dim, **dashed rim only** (`--muted` at 50%, dash 3 and 4), with no dark disc, no lit part and no halo, and the label says "Processor load not available." Rule for any app: unknown is never zero; draw the absence.

Motion: none. The lit shape steps with each reading the backend sends; the window samples and polls nothing itself. Only the rim colour fades (0.6s). The mark sits small (20px) at the top left and a close button at the top right.

**In Qt/QML**: draw the disc and the lit shape in one `Shape` with two `ShapePath`s (the lit one is a half circle on the right plus a `PathArc` half ellipse of width `r * abs(1 - 2f)` back up, `sweepFlag` chosen by `f < 0.5`); the dashed unknown rim is `strokeStyle: ShapePath.DashLine; dashPattern: [1.5, 2]` (in stroke widths). **In GTK**: Cairo path with `arc` and a scaled `arc` for the terminator, `set_dash` for the unknown state.

## 15. The quick-jump box

Opened with Ctrl+K from anywhere (Ctrl+K again or Esc closes it). A **command palette**: one input, a list, nothing else.

- **Layout.** A modal dialog, 560px wide (92% of the window on a small one), 10px padding, 14% of the window height from the top, the usual dialog surface (section 17). The input is full width, 17px, 12px 14px padding, 10px corners, `--bg` at 55% fill, `--edge` border; on focus the border turns gold and there is no outline. Under it, the list (8px gap, at most 50% of the window height, thin scrollbar), and a one-line hint underneath in `--muted` 11.5px: "↑ ↓ to choose · Enter to open · Esc to close".
- **Rows.** Flex row, 12px gap, 9px 12px padding, 8px corners. The **selected row** is `--accent` at 13% with the label in `--accent`. A row is the **label**, then a muted "in Storage" or "in Settings" suffix (12.5px) when it lives inside a page, and on the far right a **tag**, 11.5px muted, right-aligned in a 4.5em column with slight letter spacing:
  - `Page`: a page, a tab of Storage (Folders, Big files, Duplicates) or a section of Settings;
  - `Action`: a thing that already has a button (Ready to play, Mini mode, Save a health report, Mount or unmount a drive, Check for updates, Mute alerts for 1 hour, Scan again). The tag is in `--accent-text` so actions stand out from places;
  - `App`: an installed program, only offered once you type.
- **Content.** With an empty box: the pages, actions and sections (up to 40 rows, never apps). With text: the best 8.
- **Matching is forgiving.** Every word you type must fit some word of the row, in any order. A word's start beats its inside; words of five letters or more tolerate one wrong, missing, extra or swapped letter; everyday words map to the app's own ("ram" finds Memory, "wifi" finds Network, "backup" finds Snapshots) at half weight; each row also carries a few hidden everyday words ("junk" finds Cleanup). A row whose name starts with everything typed gets a bonus. Ties go pages, actions, sections, apps, then list order. Accents and case are ignored.
- **Behaviour.** The first row is selected as you type; Up and Down move (wrapping); moving the pointer over a row selects it (no hover animation); Enter or a click runs it; Esc or a click outside closes. It is a combobox for screen readers (`aria-activedescendant`). A row either opens an address or runs an action that is wired to the same function as its own button, so anything that asks first still asks. Arriving at a section or card lights its edge: the border colour goes to `--accent` and fades back over 1.6s (holding for the first 40%); border colour only, and none under Reduce motion.
- **Voice**: "Nothing by that name." when empty.

**In Qt/QML**: a `Popup`/`Dialog` with `modal: true`, a `TextField` over a `ListView` with `highlight` off and a delegate that paints its own selected state; keep the model as a plain list and filter on every `onTextChanged` (it is small). **In GTK**: `Adw.Dialog` or `Gtk.Popover` with a `Gtk.SearchEntry` and a `Gtk.ListBox` (`activate-on-single-click`), a `Gtk.Label` tag with the `dim-label` style in a fixed-width end cell.

## 16. The constellation panel

On the Games page, the last 30 days of play drawn as a small sky: **one star per game**.

- **Stars.** Games played in the last 30 days, busiest first, at most 24; with fewer than two games the panel is not shown. Radius runs from 2px to 10px on a **square-root scale** of hours (the busiest game is the biggest). Fill `--c2`, with a 1px ivory outline at 35%. The top six carry a label (12px ivory, name cut to 18 characters with an ellipsis, 5px right of the star); the rest are unlabelled so the sky stays quiet.
- **Lines.** A 1px **dotted** line (dash 2 and 5, `--label` at 55%) joins games played in the same week. In each week the games are put in order of that week's hours and each is joined to the next one only (a chain, not every pair), so a busy week draws a path and not a hairball. A pair that shares several weeks is one line.
- **Layout.** The drawing is 250px high (330px when it stands beside the list in a wide window) and as wide as the panel (480 to 1400 units, scaled to fit), and is drawn again without the fade when that width changes, so the stars and names keep their size; the panel is a card with 14px 16px padding, a card-heading `h3`, and a muted one-sentence help line ("Each star is a game, bigger for more hours. A dotted line joins games played in the same week. Choose a star to open the game's page."). Positions are not random: each star starts at a place taken from a hash of the game's key, then 80 relaxation passes push stars and their labels apart (8px gap, 14px edge padding). The same list always gives the same sky, and a game keeps roughly its place as others come and go.
- **Hover and focus.** The star ring turns gold (stroke `--accent`, 2px). A small **card** appears beside it: solid `--panel`, 1px `--divider` border, 10px corners, 13px text, 150 to 260px wide, with the name in bold, "N hours in the last 30 days" and "Hottest: 63 °C" (or "No temperature recorded"). It sits 10px to the right of the star, flips to the left when there is no room, is centred on the star vertically, and is kept wholly inside the panel. It takes no pointer events. A transparent circle 6px bigger than the star is the hit area, so small stars are easy to reach.
- **Click, Enter or Space** opens that game's page. Each star is a link for screen readers (`tabindex`, `role="link"`, a label that includes its hours).
- **Motion and cost.** Drawn once for each change of the list (or of the panel's width), fades in over 0.5s the first time, and nothing else moves: no twinkle, no glow. The panel is `contain: layout paint` and never gets the pointer glow.
- **In Qt/QML**: a `Canvas`/`Shape` drawn once from a model computed in C++ or JS; each star is a `MouseArea`/`HoverHandler` with a larger hit rect; the card is one `Rectangle` repositioned and clamped inside. **In GTK**: a `Gtk.DrawingArea` with a `Gtk.EventControllerMotion` and hit-testing against the star list; a `Gtk.Popover` as the card.

## 17. Dialogs

All dialogs share one surface and one rhythm.

- **Surface.** Solid `--panel` (96% opaque), 1px border `--edge-hover` (gold at 32%), 14px corners, 22px 24px padding, a plain confirmation 440px wide, list-heavy ones 560 to 600px, a wide soft shadow `0 24px 60px -20px` of the background at 90% and the faint top sheen. The window behind is dimmed with `--bg` at 62%. Native `<dialog>` with `showModal`, so focus is trapped and Esc works.
- **Anatomy.** A serif heading in gold (a short sentence that says what it is about), a body of 13.5px text with 1.5 line height, and a footer of buttons aligned to the right, 10px apart: the safe button first, the action last.
- **Answering no is easy and silent**: Esc, the Cancel button and a click outside all mean no. **The safe button has the focus** when the dialog opens, so Enter never does the destructive thing.
- **The action is named for what it does** ("End Firefox", "Close all 3 parts", "Remove 3 packages"), and a destructive one is the rose outlined button (`--danger`). Never a bare "OK" or "Yes".
- **Kinds**: a *confirmation* (above); a *list dialog* (what exactly will be removed, with sizes, the command if one runs, and whether it can be undone); a *preview dialog* (the health report: monospace text on `--bg` at 60%, 8px corners, scrolls inside the box while the buttons stay); a *picker* (the quick jump, section 15); a *help list* (shortcuts as `kbd` keys in a two-column grid).

### The "program changed" re-confirmation

"Close this program" always asks first, naming the program and, when it runs as several parts, how many ("Firefox is running as 4 parts; all of them will be closed."). After the owner says yes, the app **looks again** before it acts: if the program is the same one with the same parts, it is closed. If anything changed while the owner was deciding (a part joined or left, or the program is not the same), **nothing is closed** and the question is asked again, with a different shape so it cannot be clicked through by habit:

- Title: **"This program changed"**.
- The sentence about the parts comes **first and in full-strength text** (not muted), and names the parts that **joined** marked "(new)" before the rest: "Firefox changed while you were deciding. It now has 5 parts: Content (new), Network, ... and 2 more. All of them will be closed." (six names at most, then "and N more").
- The button is **"Close all 5 parts"**, in the rose destructive style, Cancel first and focused.
- It can repeat at most three times; if the program keeps changing, nothing is closed and the page says "kept changing. Nothing was closed; look again."
- A program that closed already shows "gone" and the dialog never opens; one the app is not allowed to close (the desktop itself, the app, services, background tasks, other users' programs) shows no close button and the row says why. After a polite close is asked, "Force it to close" is offered only after 5 seconds, in its own dialog that says unsaved work may be lost.

Pattern for any app: **ask, look again, act only on what was named**. The thing confirmed must be the thing acted on; if it differs, the second question shows the difference first.

**In Qt/QML**: `Dialog { modal: true; standardButtons: Dialog.NoButton }` with a custom footer, `Component.onCompleted: cancelButton.forceActiveFocus()`, rose `Button` style for the action. **In GTK**: `Adw.AlertDialog` with `set_default_response("cancel")`, `set_close_response("cancel")` and `set_response_appearance("do", Adw.ResponseAppearance.DESTRUCTIVE)`.

## 18. Tables: the Busy now style

For a long list of like things with several numbers each, use a quiet table inside one card (not a card per row):

- **The card**: a normal card with 8px 16px 14px padding and `contain: layout paint`; the table fills it with collapsed borders and 14px text.
- **Header cells**: 11.5px, bold, 0.12em letter spacing, uppercase (by styling), `--label`, left aligned (numbers right aligned), 10px 8px padding, one 1px `--divider` line under the row. No fill.
- **Body cells**: 9px 8px padding, vertically centred, a 1px `--divider` line under each row, no vertical lines, **no zebra stripes**. Numbers are right aligned and tabular. The name column takes about a third (at least 180px) and may wrap; from 1800px it takes 28% and the number columns share the rest; the action column is right aligned and as narrow as its button.
- **Row states**: hover or focus inside a row tints it with the text colour at 3%. A row that has gone is at 45% opacity. A small note line may sit under a row (12.5px muted, e.g. why it cannot be closed); a chip beside the name (11.5px) carries a short word, and goes under the name, together with the other small labels, when there is no room (the name itself is not broken for them); a row that cannot be closed says so in plain words ("Part of the desktop", "Not yours to close").
- **Sorting**: the header is a button that looks like the heading text (inherits font, no border); hover or focus turns it `--text` and underlines it. The sorted column is `--accent` with an arrow after it (down for biggest first, up for smallest first, `aria-sort` set). The default order is "busiest", a weighted score of processor, memory, graphics memory and disk (a quarter of the processor is a lot, 4 GB of memory, 2 GB of graphics memory, 50 MB/s of disk), with the weights written down next to the code. A figure the PC cannot give is a dash and sorts last, never zero. Columns the PC cannot fill (no graphics memory, no disk figures) are hidden whole.
- **Live behaviour**: refresh every 2 seconds, only while the page is on screen and the window is showing. Rows are kept by a stable key and updated in place (text written only when it changed). **While the pointer or the keyboard is on the list, the order holds still** (a row's button never moves away just before it is pressed), a row that would gain a note line reserves its height first (`visibility: hidden`) so nothing jumps, and the list re-sorts when the pointer leaves.
- **Two lists**: from 2800px the table is shown twice side by side, each with its own headings: the busier half on the left, the rest on the right. The split holds still together with the order.
- **In Qt/QML**: `TableView`/`ListView` with a header row; use a `Timer` and a model that updates roles in place; freeze reordering by suspending `DelegateModel` sort while `HoverHandler.hovered` is true. **In GTK**: `Gtk.ColumnView` with a `Gtk.SortListModel` and a `Gtk.EventControllerMotion` on the view to hold the sort while the pointer is over it.

## 19. Writing voice

- Plain language. Say what a thing is for ("Memory in use"), not what it is called inside ("RSS").
- Sentence case everywhere: "Clean up now", not "Clean Up Now". Only the small caps labels are uppercase, and by styling, not by typing.
- No jargon and no scare words. If a technical word is needed, put it in `--muted` small text beside the plain one.
- State what happened and what to do next in one or two short sentences. No exclamation marks, no emoji, no blame.
- **Destructive actions list what they will do and ask first.** A dialog for removing, cleaning or changing something shows the exact items (names, sizes, the command if one runs), says whether it can be undone, and has two clear buttons: the safe one first ("Keep", "Cancel"), the action named for what it does ("Remove 3 packages"), in the rose destructive style. Nothing destructive is ever the default button, and nothing happens on a single stray click. If the thing changed while the owner was deciding, ask again and show the change first (section 17).
- When the app cannot do something because a tool is missing, say so on the page that needs it, and name the tool.
- Status words are short: "Healthy", "Warm", "Hot", "Worth a look".

## 20. Do and don't

Do
- Keep one accent (gold) and let part colours stay in their own cards.
- Use ivory (`--text`), never pure white, and never pure black; the darkest surface is `--bg`.
- Keep text at least 4.5:1 against its card, using `--label` or lighter for small text.
- Show state with a word and a colour together.
- Use tabular numbers for anything that updates.
- Keep corners soft: 8px and up; pills for anything that is a label.
- Pause everything when hidden; honour reduce motion.
- Hold a list still while the pointer is on it.

Don't
- Don't put gold on gold: text on a gold fill is `--on-accent`.
- Don't ship a still background and call the look done: the moving aurora, twinkling stars, shooting star and pointer shift are part of it (section 10).
- Don't use red for ordinary destructive buttons (rose); keep `--alarm` for real alerts.
- Don't use heavy shadows, gradients on cards, glassy blurs or neon glows. The only glows are the faint arc glow and the pill dot.
- Don't use filled icons or emoji.
- Don't animate layout, or start a motion that never ends.
- Don't put the pointer glow on big or busy cards (charts, tables, long lists), and don't light the whole window.
- Don't let the sky turn light: the window stays dark at every hour.
- Don't show an unknown reading as zero; draw a dash or an empty outline.
- Don't write in title case, in capitals, or with exclamation marks.

## 21. Using it in another app

### The minimum to copy

1. `docs/design/lunaris-tokens.css` (or the `.json` for a non-web app): the colours, fonts and sizes.
2. The two fonts (Cormorant Garamond and Manrope), bundled with their licence files. Fall back to the stack above if missing.
3. The mark: `renderer/js/lib/mark.js` plus `packaging/icons/lunaris.svg`, or just draw your own inside the three-quarter ring. The dial: `renderer/js/lib/dial.js` and the `.dial-*` rules (section 9).
4. The living sky (required, section 10): `renderer/js/lib/sky.js` and `sky-model.js` for a web app, or a port of them for another toolkit, with aurora, twinkle, shooting star and pointer shift. The still gradient and stars are only for the cases listed under "When a still sky is allowed".
5. Optionally `motion.js`, `roll.js` and `glow.js` for page turns, rolling numbers and the pointer glow (sections 11 to 13), and the style and tint switches of section 10.

Remember that a few tokens are written with `color-mix` or `var()`. In a toolkit without those, compute the mix once: for example `--card` is `--panel` (`#171B38`) at alpha 0.66, which is `#171B38A8` in 8-digit hex (QML `#A8171B38` since QML puts alpha first).

### Token to toolkit roles

| Token | Qt palette role | QML (Material or custom) | GTK CSS (libadwaita names) |
|---|---|---|---|
| `--bg` | `Window`, `Base` | `Material.background` / window colour | `@window_bg_color` |
| `--panel` | `AlternateBase`, `Button` | popup, dialog, input background | `@card_bg_color`, `@popover_bg_color`, `@view_bg_color` |
| `--card` | none (use alpha 0.66 of `Button`) | card `Rectangle` colour | `@card_bg_color` with alpha |
| `--card-edge` / `--line` | `Mid` | border colour | `@borders` |
| `--text` | `WindowText`, `Text`, `ButtonText` | `Material.foreground` | `@window_fg_color`, `@view_fg_color` |
| `--muted` | `PlaceholderText` | secondary label | `@window_fg_color` at 70%, or a custom `--muted` |
| `--label` | `Dark` (disabled-looking text) | caption colour | custom `--label` |
| `--accent` | `Highlight` | `Material.accent` | `@accent_bg_color`, `@accent_color` |
| `--on-accent` | `HighlightedText` | text on accent | `@accent_fg_color` |
| `--accent-text` | `Link` | links and active text | `@accent_color` |
| `--c3` (healthy) | none | success colour | `@success_color` |
| `--warn` | none | warning colour | `@warning_color` |
| `--alarm`, `--danger` | `BrightText` | error and destructive colour | `@error_color`, `@destructive_color` |
| `--c1` to `--c6` | none | chart series colours | custom `--series-1` to `--series-6` |
| `--track` | `Midlight` | progress bar background | custom `--track` |
| `--font-serif` | none | heading font family | `font-family` on headings |
| `--font-sans` | `QApplication::font` | `font.family` | `font-family` on `window` |
| `--font-mono` | fixed-pitch font | monospace family | `font-family: monospace` |

For Qt, set a `QPalette` from the roles above and keep the rest of the tokens as constants in a singleton (QML `pragma Singleton`). For GTK, define the missing names in a stylesheet as `@define-color` (GTK 3 and 4) or as CSS variables (GTK 4.16 and newer) and override the libadwaita names where they exist.

### Keeping it honest

Run `node --test renderer/tests/tokens-doc.test.mjs` after any change to the palette. If you add a token to the `:root` block of `observatory.css`, add it to both token files **and name it, in backticks, in this guide**; the test fails and lists every token that is missing from any of the three, or whose value differs. Variables that a rule sets on one element (`--tone`, `--tone-text`, `--part`, `--part-text`, `--dial-colour`, `--glow-colour`, `--edge-colour`, `--logo`, `--logo-dot`, `--arrive-delay`) are not tokens and are not in the files.

One more note: `src-tauri/src/theme.rs` holds an older built-in palette (a darker `#060818` background and `#e2b96a` gold). The app only applies it when the desktop shell picks a colour that differs from it, and the stylesheet's values above are what you see by default. With a palette of the shell the small words are 70% of its text colour over its background, as light as `--muted` above, because they stand on the sky too. Use the stylesheet values for a new app.

## 22. Checklist for bringing an existing app to this look

Work in this order; each step leaves the app usable, and the early ones change the most for the least work.

1. **Tokens.** Copy `lunaris-tokens.css` (or the `.json`) in as the single source of colour, type and size. Replace every hard-coded colour in the old app with a token (search for `#`, `rgb(`, named colours). Compute the `color-mix` ones once if the toolkit has no `color-mix`. Make the background `--bg`, text `--text` (never pure white), the one accent `--accent`. Keep the old app's colours only for data series, mapped onto `--c1` to `--c6`. Add a test like `tokens-doc.test.mjs` so the copy cannot drift.
2. **Fonts.** Install Cormorant Garamond (titles) and Manrope (everything else); they are not bundled in the Lunaris repository, so bundle them with their licence files in your app or name them in your README and installer, with the fallback stacks from section 3. Turn on tabular figures for every number that updates. Set the size scale and the `--fs` steps.
3. **Surfaces.** Window `--bg`; cards with `--card` (or solid `--panel` when there is no sky), 1px `--card-edge` border, 18px corners, the sheen, and the hover edge. Tiles, dividers and the sidebar from section 5. Add the living sky from section 10 behind everything: crescent, drifting aurora, twinkling stars, shooting star and pointer shift, paused when hidden and still under Reduce motion. A still background is not enough unless one of the listed exceptions applies. Check text contrast on cards: 4.5:1 or better.
4. **Controls.** Outlined gold buttons, the one filled call to action, rose destructive buttons, chips and tags, the segmented control, the switch, inputs with gold focus, 2px gold focus outlines, line icons at stroke 1.8 (section 6 and 7). Replace dialogs with the pattern of section 17 (safe button focused, action named). Put the mark and the dial where the old app has its logo and gauges.
5. **States.** Give every status a tone (cool, warm, hot, alarm) with a word beside the colour, `--c3`/`--c1`/`--hot`/`--alarm`. Unknown readings are a dash or an empty outline, never zero. Add the sky moods only if you have a real "needs attention" signal, and never let heat alone raise the alarm mood.
6. **Motion.** Add the one easing curve, page turns (first eight cards, 40ms apart), the first-draw dial sweep, rolling numbers for live readings, and the pointer glow on small cards only (sections 11 to 13). Add a Reduce motion switch that follows the system by default, and pause everything while the window is hidden. Test on a slow machine: nothing animates layout, blur or shadows in loops.
7. **Voice.** Rewrite labels in plain language and sentence case, no exclamation marks, no emoji, no jargon without a plain word beside it. Destructive actions list what they will do and ask first (section 19). Add the quick-jump box (section 15) if the app has more than five pages.
8. **Check.** Run the drift test; open the app next to Lunaris and compare the card edge, the gold, the number type and the spacing; try it with Reduce motion on, with the window hidden, and with a very small and a very large window. Before calling it done, watch the real window for a minute and tick off: aurora moving, stars twinkling, a shooting star seen, stars shifting with the pointer, crescent visible. If any is missing, the restyle is not finished.
