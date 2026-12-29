---
name: Jenever
description: Roblox Studio on Linux, managed from a building-instructions booklet.
colors:
  rail-blue: "#1c64d8"
  next-yellow: "#ffcd03"
  next-yellow-hover: "#ffd93d"
  next-yellow-edge: "#e6b800"
  yellow-ink: "#14110a"
  yellow-ink-muted: "#4a3f12"
  status-green: "#4cc38a"
  dark-ground: "#0e1726"
  dark-panel: "#172235"
  dark-raised: "#1f2d44"
  dark-raised-hover: "#283a58"
  dark-raised-pressed: "#1a263a"
  dark-input: "#0a111d"
  dark-edge: "#2a3a55"
  dark-edge-strong: "#3a5078"
  dark-ink: "#f3f5f8"
  dark-muted: "#9aa8bd"
  dark-placeholder: "#8593a8"
  dark-done: "#6aa6ff"
  dark-red: "#e5323b"
  dark-error-ground: "#3a1620"
  dark-warning-ground: "#3a3110"
  light-ground: "#e6edf5"
  light-panel: "#ffffff"
  light-raised: "#eef2f8"
  light-raised-hover: "#e1e8f2"
  light-raised-pressed: "#d3dce9"
  light-input: "#f7f9fc"
  light-edge: "#c9d4e3"
  light-edge-strong: "#9fb0c8"
  light-ink: "#151a22"
  light-muted: "#526075"
  light-placeholder: "#5c6a7f"
  light-done: "#0b57c9"
  light-red: "#d01e26"
  light-error-ground: "#fde8e9"
  light-warning-ground: "#fff6cc"
typography:
  display:
    fontFamily: "Archivo"
    fontSize: "40px"
    fontWeight: 900
  headline:
    fontFamily: "Archivo"
    fontSize: "36px"
    fontWeight: 900
  numeral:
    fontFamily: "Archivo"
    fontSize: "46px"
    fontWeight: 900
    lineHeight: 0.9
  numeral-open:
    fontFamily: "Archivo"
    fontSize: "64px"
    fontWeight: 900
    lineHeight: 0.9
  title-open:
    fontFamily: "Archivo"
    fontSize: "22px"
    fontWeight: 900
  title-group:
    fontFamily: "Archivo"
    fontSize: "19px"
    fontWeight: 900
  title-step:
    fontFamily: "Archivo"
    fontSize: "17px"
    fontWeight: 900
  title-row:
    fontFamily: "Archivo"
    fontSize: "15px"
    fontWeight: 600
  body:
    fontFamily: "Archivo"
    fontSize: "14px"
    fontWeight: 400
  detail:
    fontFamily: "Archivo"
    fontSize: "13px"
    fontWeight: 400
  label:
    fontFamily: "Archivo"
    fontSize: "12px"
    fontWeight: 800
  mono:
    fontFamily: "monospace"
    fontSize: "13px"
    fontWeight: 400
rounded:
  callout: "3px"
  md: "6px"
  full: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  row: "14px"
  lg: "16px"
  xl: "20px"
  xxl: "24px"
  page: "32px"
components:
  button-next:
    backgroundColor: "{colors.next-yellow}"
    textColor: "{colors.yellow-ink}"
    typography: "{typography.title-group}"
    rounded: "{rounded.md}"
    padding: "15px 44px"
  button-next-hover:
    backgroundColor: "{colors.next-yellow-hover}"
  button-next-pressed:
    backgroundColor: "{colors.next-yellow-edge}"
  button-open-action:
    backgroundColor: "{colors.yellow-ink}"
    textColor: "{colors.next-yellow}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
  button-secondary:
    backgroundColor: "{colors.dark-raised}"
    textColor: "{colors.dark-ink}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
  button-secondary-hover:
    backgroundColor: "{colors.dark-raised-hover}"
  button-danger:
    backgroundColor: "{colors.dark-red}"
    textColor: "#ffffff"
    rounded: "{rounded.md}"
  nav-item:
    textColor: "#ffffff"
    typography: "{typography.title-row}"
    rounded: "{rounded.md}"
    padding: "9px 14px"
  nav-item-current:
    backgroundColor: "{colors.next-yellow}"
    textColor: "{colors.yellow-ink}"
    rounded: "{rounded.md}"
    padding: "9px 14px"
  rail:
    backgroundColor: "{colors.rail-blue}"
    width: "210px"
    padding: "28px 16px"
  step-card:
    backgroundColor: "{colors.dark-panel}"
    textColor: "{colors.dark-ink}"
    rounded: "{rounded.md}"
    padding: "16px"
    height: "150px"
  open-step:
    backgroundColor: "{colors.next-yellow}"
    textColor: "{colors.yellow-ink}"
    rounded: "{rounded.md}"
    padding: "18px 22px"
  callout-done:
    textColor: "{colors.dark-done}"
    typography: "{typography.label}"
    rounded: "{rounded.callout}"
    padding: "3px 8px"
  callout-pending:
    textColor: "{colors.dark-muted}"
    typography: "{typography.label}"
    rounded: "{rounded.callout}"
    padding: "3px 8px"
  input:
    backgroundColor: "{colors.dark-input}"
    textColor: "{colors.dark-ink}"
    rounded: "{rounded.md}"
  row:
    typography: "{typography.title-row}"
    padding: "14px 0"
---

# Design System: Jenever

## Overview

**Creative North Star: "The Building-Instructions Booklet"**

Getting Roblox Studio running on Linux is a build, so the manager reads like the booklet that comes in the box. The Overview numbers every part of the setup as a step card with a big Archivo Black numeral, a title, one line of detail, and a small outlined parts callout naming what that step put in place. One page, one glance: is Studio ready, and if not, which numbered step is missing.

The booklet comes in two printings that share one rail and one yellow. The dark printing is night-blue pages with slightly lifted panels; the light printing is pale blue-grey pages with white panels. The app follows the desktop's colour scheme and falls back to dark when the scheme is unknown. A saturated blue rail owns the left edge in both. Yellow with near-black ink marks the next thing to do and the page you are on; everything else is grey, blue-grey, or ink.

The system is flat and printed: 2px edges instead of shadows, heavy ink rules under section titles, 6px corners everywhere. There is no motion beyond iced's control states; the signature is a state change, not an animation. When an optional step is unfinished it leaves the grid and spans the page as a yellow slab, and Launch steps back to grey; when it is finished it drops back into the grid with a blue numeral.

**Key Characteristics:**
- Numbered step cards in a three-column grid, each with a parts callout and at most one grey action.
- A single yellow focus per screen: the Launch / Set up button, or the open step slab.
- A 210px saturated-blue rail with the current page as a yellow tab.
- One family, Archivo, in four weights; Black carries numerals and every title.
- Flat panels with 2px edges; no shadows anywhere.
- Two variants (dark, light) with identical structure, chosen by the desktop scheme.

## Colors

Two printings of the same booklet: blue-grey neutrals that flip between night and day, plus a fixed rail blue and a fixed instruction yellow that never change between them.

### Primary
- **Instruction Yellow** (next-yellow): the next thing to do. Fills the Launch and Set up buttons, the open step slab, and the current-page tab on the rail. Hover lightens to next-yellow-hover, press darkens to next-yellow-edge, which is also the open step's 2px edge. Always carries yellow-ink text, never white.
- **Rail Blue** (rail-blue): the sidebar rail in both variants, dark enough to carry white text (about 5:1). Also the text-selection tint at 35% alpha in inputs.

### Secondary
- **Finished Blue** (dark-done / light-done): the numeral of a finished step, the outline and text of a "done" parts callout, and the focus edge of inputs and pick lists. A lighter blue on dark pages, a deeper one on light pages.

### Tertiary
- **Signal Red** (dark-red / light-red): destructive actions only (Stop, Delete, Reset) and the error banner edge. Error text uses iced's danger text style from the same palette.
- **Status Green** (status-green): the "Studio is running" light on the rail and the theme's success colour in dark; light uses a deeper green (#1a8a55) set inline in the theme.

### Neutral
- **Ground** (dark-ground / light-ground): the page behind everything.
- **Panel** (dark-panel / light-panel): step cards, the progress card, the flags list card.
- **Raised** (dark-raised / light-raised, with -hover and -pressed): grey buttons and the notice banner.
- **Input Well** (dark-input / light-input): text inputs, pick lists, code and JSON wells.
- **Edge** (dark-edge / light-edge): the 2px panel outline, row rules, the progress track, resting input borders.
- **Strong Edge** (dark-edge-strong / light-edge-strong): grey button outlines, hovered input borders, the scroller, notice outline.
- **Ink** (dark-ink / light-ink): body text and the heavy section rule under group titles.
- **Muted** (dark-muted / light-muted): descriptions, paths, subtitles, unfinished numerals and pending callouts.
- **Yellow Ink** (yellow-ink, with yellow-ink-muted for secondary text): every text on yellow, and the open step's button ground.

### Named Rules
**The One Yellow Action Rule.** At most one yellow button is pressable on a screen. When an optional step is open, it takes the yellow and Launch becomes a grey secondary button; the open step's own button is ink with yellow letters, never a second yellow fill.

**The Fixed Rail Rule.** Rail Blue and Instruction Yellow are identical in both variants; only the neutrals, the finished blue and the red change with the scheme.

Yellow also appears, outside actions, as the 2px edge of the progress card, the progress bar fill, and the warning banner edge: work in flight and caution. It is never a fill there, so it does not compete with the one yellow action.

## Typography

**Display Font:** Archivo Black (bundled, OFL)
**Body Font:** Archivo Regular, with SemiBold and ExtraBold (bundled, OFL)
**Label/Mono Font:** Archivo ExtraBold for callouts; the platform monospace for flag names, commands and JSON

**Character:** One grotesque in four weights. Black is loud and wide, like the numerals in a printed manual; Regular stays quiet and legible at 13-14px. The default text size is 14px so controls read below the 15px row titles they sit beside.

### Hierarchy
- **Display** (900, 40px): "Roblox Studio" at the top of the Overview only.
- **Headline** (900, 36px): page titles on Tools, MCP servers, Fast flags, Settings.
- **Numeral** (900, 46px, line-height 0.9): step numbers in cards; 64px in the open step. Blue when done, muted when not, yellow-ink in the open step.
- **Title** (900): open step 22px, group titles 19px, step card titles 17px. The big Launch / Set up / Stop label is 19px Black.
- **Row title** (600, 15px): titles of rows in groups; rail nav items (current page in 800).
- **Body** (400, 14px): default text, buttons, banners, intro paragraphs.
- **Detail** (400, 13px): row subtitles, step details, paths; always in Muted.
- **Label** (800, 12px): parts callouts and status badges, sentence case.

### Named Rules
**The Black Titles Rule.** Every title that names a thing in the booklet (numeral, page, group, step) is Archivo Black. Row titles step down to SemiBold; nothing in between.

## Layout

A fixed 210px rail on the left (padding 28px 16px): the "Jenever" wordmark (30px Black) with a 13px tagline, a 28px gap, the five nav items, then a spacer pushing the status light and version to the foot. The content column scrolls, is centred, capped at 860px and padded 32px.

Pages stack at 20px: page title, banners (8px apart), page body. The Overview stacks at 24px: header row (display title and subtitle on the left, the big action on the right, 20px gap), the open step slab if any, the step grid, then the "Also here" group.

The step grid is three equal columns with 12px gaps and fixed 150px rows; cards are 16px padded with the callout and action pinned to the foot. Other pages are groups: a 19px Black title, 8px, a 3px ink rule, then rows separated by 2px edge rules. A row is 14px top and bottom, a title over a 13px muted subtitle (2px apart) on the left, its control on the right, 16px between. Controls in a row sit 8px apart. The manager window opens at 1000 x 720; the launch splash at a fixed 440 x 200, so tiling window managers float it.

**The Unboxed Groups Rule.** Groups sit directly on the ground under their ink rule. Only steps, the progress card, banners and code wells are boxed.

## Elevation & Depth

The system is flat. There are no shadows anywhere. Depth is tonal and drawn: panels sit one step lighter than the ground in dark (one step whiter in light) and are outlined with a 2px edge; buttons sit on Raised with a 1.5px strong edge; inputs sink into the darker Input Well. The only "lift" is colour: the open step is a solid yellow slab.

**The Printed Page Rule.** Separate things with lines and tone, never with shadow or blur.

## Shapes

One corner: 6px on every button, panel, input, banner and tab. Parts callouts and the progress bar are tighter at 3px so they read as small printed tags. Status dots (10px) and the scroller are fully round. Rules are square-ended and full width: 3px ink under group titles, 2px edge between rows. Border weights are a short ladder: 2px for panels, banners and the open step; 1.5px for buttons, inputs and callouts; 1px for code wells.

## Components

### Buttons
Text labels only, no icons; tactile and plain.
- **Shape:** gently rounded (6px).
- **Next (yellow):** Instruction Yellow fill with yellow-ink text. The Overview's Launch / Set up is 19px Black with 15px 44px padding. Hover lightens, press darkens; disabled fades fill and ink to 40%.
- **Secondary (grey):** Raised fill, ink text, 1.5px strong-edge outline. The default for every other action, including step actions and Launch while a step is open.
- **Open action:** yellow-ink fill with yellow text, used only inside the open step slab.
- **Danger:** red fill, white text; Stop, Delete, Reset only.
- **Text:** no fill at rest, Raised on hover; banner Dismiss.

### Chips
- **Parts callout:** 12px ExtraBold label in a 1.5px outlined box, 3px corners, 3px 8px padding, no fill. Finished-blue outline and text when the step is done, Muted when it is not. The same callout is used as the status badge beside controls on other pages.

### Cards / Containers
- **Step card:** Panel ground, 2px Edge, 6px corners, 16px padding, 150px tall. Numeral and Black title share a bottom-aligned row (12px gap), the muted detail under it, the callout and a single grey action at the foot.
- **Open step:** spans the full content width above the grid; yellow ground, 2px next-yellow-edge, 18px 22px padding, a 64px yellow-ink numeral, a 22px Black title over a 14px yellow-ink-muted detail, and the ink open-action button on the right.
- **Progress card:** Panel ground with a 2px yellow edge, 18px padding; 17px ExtraBold step name, a grey Cancel, an 8px yellow-on-edge progress bar, muted detail.
- **Banners:** 10px 16px padding, 14px text with a text-style Dismiss. Error: error ground, 2px red edge. Warning: warning ground, 2px yellow edge. Notice: Raised ground, 2px strong edge.
- **Well:** Input Well ground, 1px Edge, 12px padding, 13px monospace.

### Inputs / Fields
- **Style:** Input Well ground, 1.5px Edge border, 6px corners; placeholder in its own placeholder tone.
- **Hover / Focus:** border goes to Strong Edge on hover and Finished Blue on focus (pick lists likewise when opened). Selection is Rail Blue at 35%.
- **Disabled:** value drops to Muted.

### Navigation
- **Rail:** Rail Blue, white text throughout (tagline at 94%, version at 88%).
- **Items:** 15px SemiBold, 9px 14px padding, full rail width; hover is white at 16% alpha.
- **Current page:** a yellow tab with yellow-ink 15px ExtraBold text.
- **Status foot:** a 10px dot (green when Studio runs, white when only Wine runs, white at 50% when idle) beside a 13px SemiBold state line.

### Scrollbar
No track; a thin fully round scroller in Strong Edge that turns Muted when hovered or dragged.

## Do's and Don'ts

### Do:
- **Do** give every setup part a numbered step card with a Black numeral, a muted detail, a parts callout and at most one grey action.
- **Do** keep exactly one yellow action pressable: Launch / Set up, or the open step, never both.
- **Do** put yellow-ink (#14110a) text on every yellow surface.
- **Do** separate with 2px edges and the 3px ink section rule; keep corners at 6px (3px for callouts).
- **Do** set every titled thing in Archivo Black and row titles in SemiBold 15px, with 13px muted subtitles.
- **Do** read every colour from the Colors palette for the current scheme so both printings stay in step.

### Don't:
- **Don't** add shadows, blur or gradients; the booklet is printed and flat.
- **Don't** fill a second button yellow, or use yellow as a fill for anything that is not the next action or the current page.
- **Don't** use red for anything but destructive actions and errors.
- **Don't** box a group of rows; groups sit on the ground under their ink rule.
- **Don't** change Rail Blue or Instruction Yellow between the dark and light variants.
