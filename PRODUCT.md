# Product

<!-- impeccable:product-schema 1 -->

## Platform

desktop

Native Linux desktop app written in Rust with iced 0.14 (wgpu / tiny-skia renderers, Wayland). Not a web surface: controls are iced widgets, styling is Rust code (`crates/jenever/src/ui/`), and screenshots come from the running window.

## Users

Roblox game developers on Linux who want Roblox Studio to just work. They mostly start Studio from the app menu or a `roblox-studio:` link; they open Jenever's manager window briefly: to set things up, check that everything is healthy, update, press Launch, or fix one thing, then close it.

## Product Purpose

Jenever runs Roblox Studio on Linux inside a Wine prefix. It downloads Gin (Wine with Roblox Studio fixes), creates the prefix, installs and updates Studio, WebView2 and DXVK, adds Microsoft's common fonts, registers the `roblox-studio:` link handler and menu entries, manages fast flags, and exposes MCP servers so AI assistants can edit places in Studio or debug Studio under Wine. Success: Studio starts and stays working with as little time spent in Jenever as possible.

## Positioning

A dedicated Roblox Studio launcher built around Gin, a Wine build patched for Studio on Wayland, rather than a general-purpose Wine bottle manager. One prefix, one app, set up in one action.

## Operating Context

- Manager window (1000×720): Overview (status of Wine, prefix, Studio, WebView2, DXVK, fast flags, link handler; the Launch / Set up / Stop action), Tools (Wine tools, winedbg, logs, stop/repair), MCP, Fast flags, Settings.
- Launch splash (440×200): opened by `jenever run`, shows update progress while Studio starts, closes once Studio runs.
- Used on KDE and GNOME Wayland desktops. The manager is always dark, whatever the desktop uses (the user's decision, 2026-12-06); the Wine prefix still follows the desktop's scheme when "Match dark mode" is on.
- Headless CLI (`jenever setup|update|stop|mcp`) shares the same jobs.

## Capabilities and Constraints

- Glance-first: the common visit is open, read status, act once, close. Deep settings and debugging tools exist but are the rare path.
- iced widgets only; no web technologies.

## Brand Commitments

None fixed: no logo or brand colours exist yet. The name (Jenever, the Dutch gin) is the only given.

## Evidence on Hand

No screenshots, testimonials or marketing assets. Do not invent user counts or compatibility claims.

## Product Principles

1. Launching Studio is the point; everything else supports it.
2. Status is read at a glance: what is ready, what is not, and the one action that fixes it.
3. Deep tools stay available but out of the way of the common path.
4. Say plainly what Jenever will do to the user's system before it does it.
