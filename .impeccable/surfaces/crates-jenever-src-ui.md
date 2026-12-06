---
version: 1
slug: "crates-jenever-src-ui"
primary_target: "crates/jenever/src/ui"
related_targets: []
---

# Jenever manager window

Scope: the iced manager window (Overview, Tools, MCP, Fast flags, Settings) and the launch splash. Mode: Operate. Glance-first: open, read status, act once, close.

User additions to the chosen direction: Launch at the top of the Overview; a dark booklet and a light one, following the desktop's colour scheme (dark when it is unknown).

## Direction contract

THESIS: Getting Studio running is a build, so the manager reads like a building-set instruction booklet: every part of the setup is a numbered step with a parts callout, and the one unfinished step is the only yellow on the screen. It refuses the libadwaita boxed-preference list the category ships.

OWN-WORLD: Two booklets. Dark: night-blue ground #0e1726, step panels #172235 with a 2px #2a3a55 edge, ink #f3f5f8, muted #9aa8bd, finished numerals #6aa6ff. Light: pale blue-grey ground #e6edf5, white panels with a 2px #c9d4e3 edge, ink #151a22, muted #526075, finished numerals #0b57c9. Blue #1c64d8 owns the sidebar rail in both. Yellow #ffcd03 with near-black ink is reserved for the current-page tab and the single next action: Launch when nothing is open, otherwise the open step (a filled yellow slab with an ink button) while Launch steps back to grey. Every other button is grey. Groups on the other pages sit on the ground under a heavy ink rule, rows split by 2px rules; only steps and notes are boxed. Red #e5323b only for destructive actions. Archivo Black for numerals, page and step titles; Archivo for everything else. Parts callouts are small outlined boxes, 1.5px, ExtraBold. Corners 6px.

STORY: The visitor sees whether Studio is ready and presses Launch; when something is missing they see which numbered step it is and press its one button; then they leave.

FIRST VIEWPORT: Blue rail on the left, 210px: Jenever in Archivo Black, the nav with the current page as a yellow tab, Studio/Wine state at the foot. Top of the content: "Roblox Studio" at 36px Black with the version and channel under it and the yellow Launch button at the right. Below it a three-column grid of numbered step cards: Wine, Prefix, Roblox Studio, WebView2, DXVK, Link handler, each with a big numeral, title, detail, callout and its action. An unfinished step leaves the grid and spans the full width as the yellow panel. Fast flags and folders follow as plain rows.

FORM: Assembly Instructions; position 1 on the ordered list (IMPECCABLE'S PICK, chosen over the dealt Stoneware Kruik); seed:0d54895829b65cb6. Signature move: the step numerals and the single yellow next-step panel; finishing a step drops it back into the grid with a blue numeral. Motion: none beyond iced's control states; the move is state, not animation.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
