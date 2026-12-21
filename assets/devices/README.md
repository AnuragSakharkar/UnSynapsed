# Device artwork

UnSynapsed embeds these files at compile time, so the standalone app has the same device views as the source build.

| File | Contents |
| --- | --- |
| `products.art` | 335 product images, indexed by model |
| `top.art` | 88 full-size Customize illustrations and 3 interchangeable plate layers. One additional top view uses the skin |
| `diagrams.json` | Image placement and callouts for 89 products and 20 side views |
| `boards.art` | 93 keyboard and keypad images shared across hardware variants |
| `controller.json` | Controller button and stick positions |
| `guides.art` | 17 hardware shortcut diagrams |
| `surfaces.art` | 26 mouse mat calibration images |
| `keys.json` | Keyboard and keypad outlines, aspect ratios and shared controls for 114 models |
| `paddles.json` | 48 controller paddle and shoulder button outlines |
| `sides.art` | 20 side views |
| `sides.json` | 157 clickable regions aligned to the side views |
| `UnSynapsed.skin` | 12 device layers and thumbnails in use, plus 6 alternate hardware views |

## Display artwork

The OLED resources use the product art from the BlackWidow V4 Pro 75% and Kraken V4 Pro packages. The keyboard and receiver have separate menu sheets and animation timings.

- `oled/presets.art` contains the display gallery. Each device offers 6 animations, 10 still images and 104 emotes. The archive stores shared pictures once.
- `oled/banners.art` contains the eight 232 × 20 PNG strips in device order. The display already has these strips. The editor uses the pictures for previews and sends the strip number with the text.
- `oled/saver-*.gif` contains the three animated screen saver previews.
- `oled/*-en.art` and `oled/*-zh.art` contain compressed menu pixels for English and Simplified Chinese. Selecting a language replaces the menu graphics only after confirmation.

See the [device guide](../../docs/adding-a-mouse.md#embedded-artwork-and-access) for the image format and coordinates. The Sidewinder logo and interface icon sheet live in the parent directory.

The hardware images and vendor marks come from Razer Synapse. They remain the property of their respective owners. The project's MIT license applies to the source code and does not grant rights to third-party artwork.
