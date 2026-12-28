# Vetvi artwork

![Vetvi](vetvi-64.png)

Use [vetvi.svg](vetvi.svg) as the master for the transparent owl. Its mint brow forms a V over a rounded blue face. Keep the two small highlights, the open gap between the shapes and the original proportions. Use the one-color mark on light backgrounds when color is unavailable.

| Use | Artwork |
| --- | --- |
| Documents and web | [SVG](vetvi.svg), [1024 px PNG](vetvi.png) |
| Single-color printing | [SVG](vetvi-mono.svg), [1024 px PNG](vetvi-mono.png) |
| Tab bar, home and settings | [64 px PNG](vetvi-64.png) |
| Desktop tile | [SVG](../../packaging/vetvi.svg), [1024 px PNG](../../packaging/vetvi.png) |
| Windows app and installer | [ICO](../../packaging/vetvi.ico) |
| macOS app | [ICNS](../../packaging/vetvi.icns) |
| Linux desktop and X11 windows | [SVG](../../packaging/vetvi.svg), [128 px PNG](../../packaging/vetvi-128.png) |

The sRGB colors are mint `#4DE9CC`, blue `#548CFC`, ink `#0B0F1C` and ivory `#FAF7F2`. The desktop tile has a slate background (`#2B2F3A`) and transparent outer corners.

## Regenerate the exports

Ordinary builds use the checked-in files. To update the artwork, edit only `assets/brand/vetvi.svg` and keep the view box at 384 × 384. From the repository root, run the following command with Node.js and Tauri CLI 2.13.1 on `PATH`.

```sh
node scripts/brand.mjs
```

You can pass the path to the Tauri executable or the `@tauri-apps/cli/tauri.js` entry point as the first argument. The script exports the transparent and single-color marks, generates the desktop tile and converts it to the platform formats. It never runs as part of app startup. Review the small sizes on both themes and run `cargo test --locked -p vetvi-app brand` before committing the exports.
