# ADR 0020: Seasonal winter garland

Date: 2026-12-09. Status: accepted by the owner in chat.

## Context

Lightcal already offers an optional background decoration ([ADR 0013](0013-koi-pond.md)): koi swimming behind the calendar grid, off by default and gated so no timer runs while hidden or occluded. The owner asked for a winter holiday counterpart: a seasonal **Snow** mode available from December 1 through March 1 combining top-edge retro garland lights, gentle falling snow, and subtle scale-aware inter-row fairy lights.

## Decision

- **Settings › Calendar replacement:** The **Koi pond** switch is replaced by a mutually exclusive **Decoration** segmented selector (`Track` / `Segment`) so Koi and the winter decoration never run at the same time. The default for fresh installations stays **Off** (`decoration: "none"`).
- **Seasonal availability (Dec 1 – Mar 1):**
  - Seasonal visibility is determined strictly by the local wall-clock calendar date `today` (`month == 12`, `month == 1`, `month == 2`, or `month == 3 && day == 1`), regardless of which month the user browses in the calendar grid.
  - During Dec 1 – Mar 1 inclusive, Settings › Calendar shows three segments: **Off**, **Koi**, **Snow**.
  - Outside the winter season (Mar 2 – Nov 30), the **Snow** segment is hidden from Settings (`Off` and `Koi` only) and the popup shows no winter decoration.
- **Persistence and backward compatibility:**
  - User preference is saved under `decoration` (`none` | `koi` | `garland`, where `"garland"` maps to the **Snow** option; `"snow"` is also accepted as a benign alias for `"garland"`). Selecting **Snow** persists across seasons: off-season (`Mar 2 – Nov 30`) it renders cleanly without winter effects and displays `Off` in Settings, then automatically re-activates on December 1 unless the user explicitly selects `Off` or `Koi` in the meantime.
  - Legacy `preferences.json` files without `"decoration"` and with `"show_koi": true` migrate automatically to `CalendarDecoration::Koi` with no startup warning; `set_decoration` keeps `show_koi` synchronized.
- **Visual design (`ui/garland.slint`, `ui/calendar.slint`):**
  - **Top bezel garland (`WinterGarland`):** a fine three-arc catenary wire draped across the top bezel of the calendar popup with nine muted retro multicolor teardrop bulbs (warm amber, soft coral, spruce teal, frost blue — calibrated separately for Light and Dark themes), plus a passive hover zone that brightens nearby bulbs without blocking header clicks (`+5 px` top nudge inside the 44 px header, zero popup height change).
  - **Falling snow, snowdrifts, and ledge puffs (`WinterSnowfall`, `WinterSnowdrifts`, `WinterLedgeSnow`):** multi-depth soft flakes and delicate crossed-arm ice crystals drifting behind the header, day grid (drawn cleanly over the hoisted shaded-weekday bands), and agenda across `Standard` (`376 × 456`), `Large` (`376 × 456`), and `Larger` (`376 × 468`), grounded by layered bottom snowdrifts calibrated to preserve Dark/Light contrast behind busy agenda rows and three windswept snow puffs resting atop the agenda divider shelf.
  - **Scale-aware inter-row retro bulbs (`WinterRowGarlands`):** two delicate 7-arch catenary strands along the row-2 and row-4 seams, dynamically bound to `grid.lead`, `col-width`, and `row-height` (adapting cleanly across `Standard` / `Large` / `Larger` and `show-week-numbers` on/off) with miniature 4-color teardrop bulbs and socket caps tucked inside the open diamond intersections between rounded day tiles.
- **Chasing Morse twinkle, hover, and zero idle CPU:**
  - `crates/lightcal/src/morse.rs` encodes `"koona app merry christmas support me"` in International Morse over a `60 s` cycle (staggered across 3 smooth incandescent chasing channels `[0.20, 1.0]`), paired with a gentle `4 s` sinusoidal breath driven by the shared `KOI_CLOCK_WRAP_SECS` (`960 s`) Rust timer (`960 s` is an exact multiple of `60 s`, `4 s`, and every snowflake period `12–32 s`), inheriting all `KoiPace` visibility, occlusion, display-on, lock-screen, and OS Animation-effects gates from [ADR 0013](0013-koi-pond.md). When Animation effects are off, all bulbs rest steadily lit (`1.0`) and snowdrifts/flakes stay still with zero running timer.

## Consequences

- No extra timer thread or image asset is added; headless snapshots pin `koi_clock` and `today` so winter and off-season renders stay deterministic.
- Preferences remain schema-version 1 compatible in both directions.
