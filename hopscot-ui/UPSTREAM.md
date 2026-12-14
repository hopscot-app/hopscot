# Upstream source and license record

Source reviewed: [grapedjuice/ytm-rs](https://github.com/grapedjuice/ytm-rs), commit `d451ca2d12d85caf28b91545444950d370d235f1` (10 December 2026 checkout). The upstream repository declares `GPL-3.0-only`; this subproject is therefore also marked `GPL-3.0-only`. The complete upstream GPL text is retained at `licenses/GPL-3.0-only.txt`.

## Source map

| ytm-rs source | Use in this product UI | Treatment |
|---|---|---|
| `src/theme.rs` | Palette values, cubic easing, 0.65 motion multiplier, Inter weights, Lucide font, core egui visuals | Direct values and small functions copied; app-wide preset/file-theme integration removed; `install_style` adapted to a small explicit palette API |
| `src/ui/widgets.rs::pill_button`, `icon_button_turning`, `check`, `side_tip`, `focus_ring`, `menu_divider` | Buttons, icon actions, checkboxes, tooltip placement and focus feedback | Rendering/interaction patterns adapted to a palette argument and stripped of YTM song/preset hooks. Exact copy is limited to `side_tip`'s alignment behavior |
| `src/ui/pages.rs::page` | Product page entrance | The 320 ms cubic ease-out, 15% initial opacity and 18 pt upward travel are used in the product app and component showcase. |
| `src/ui/arrive.rs` | Scroll-in card transitions in the product app and component showcase | Uses the pinned upstream's 0.65 multiplier for a 559 ms fade and 45.5 ms stagger, with a 16 pt quintic rise and paint-only transform. Device chips reveal from left to right. |
| [`src/ui/wheel.rs`](https://github.com/grapedjuice/ytm-rs/blob/ec8a499aa814bb194d0211950baae730160cd815/src/ui/wheel.rs) | Mouse-wheel glide and touchpad scrolling in the product app | Adapts the input filter and representative tests. Hopscot's reduced-motion preference bypasses the filter. |
| `src/ui/widgets.rs::popup_extras`, menu row drawing, Material 3 preset | Product dropdowns | Preserves the default-speed 240 ms scale from 0.98 and 200 ms, 6 pt label slide; egui retains popup focus and dismissal. |
| `src/ui/shell.rs::sidebar`, `nav_bg` | Product navigation hover and selection | Uses the separate upstream 150 ms hover and 200 ms selection inputs, animated icon/text tint and row fill, plus 4 pt hover travel and pressed fill. |
| `src/ui/shell.rs::volume_slider`, `toast` | Product sliders and notifications | Pointer math, painted track and cubic transition timing adapted; app-specific volume state removed. |
| `src/ui/titlebar.rs::notch_button`, `button_radius` | Gallery window button preview | Geometry, radius, hover interval, cursor and icon treatment adapted. The product app keeps native OS decorations. |
| `src/ui/dialogs.rs` input/confirmation rows | Product forms and pairing panels | Interaction and palette patterns adapted to egui controls; music-specific state removed. |
| `assets/fonts/Inter-*.ttf`, `assets/fonts/lucide.ttf` | Bundled UI type and icon faces | Font binaries copied unchanged. Their upstream font license notices are retained in `licenses/LICENSE-inter.txt` and `licenses/LICENSE-lucide.txt` |

## Components added where upstream has no generic control

The upstream app's switch, generic device card and Hopscot navigation are not public standalone widgets. Those product controls are new implementations using the extracted palette, spacing and interaction conventions. They are not represented as verbatim ytm-rs implementations.

The pinned motion source also matches upstream HEAD `de1ed9650fb1ada0261f4cba74e7f3a58e8bf3c5` for the files listed above.

## Change and attribution notice

This component foundation is derived from the ytm-rs UI and has been adapted for Hopscot. It is not the full ytm-rs UI, and it does not include music features, third-party themes, audio, playback or ytm-rs window-management code. Copyright/licensing terms from upstream remain applicable to the derived files; changes should continue to carry this source record.
