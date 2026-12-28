# Read pixels from the disposable demo client's captured bitmap only.
# These predicates are synchronization points, not visual regression tests.
if (-not ('VetviDemoPixels' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class VetviDemoPixels {
    public static bool Ready(IntPtr bitmap, int stride, int w, int h, int bpp, string check) {
        if (bpp != 3 && bpp != 4) throw new ArgumentException("Unsupported client bitmap");
        int bands = 0;
        if (check == "badges") {
            // Require both contextual keys at the top and the footer dock.
            int toolbar = 0, dock = 0;
            for (int y = 0; y < h; y += 3) {
                if (y > h/4 && y < h*9/10) continue;
                for (int x = 0; x < w; x += 3) {
                    int i = y*stride + x*bpp;
                    int b = Marshal.ReadByte(bitmap,i), g = Marshal.ReadByte(bitmap,i+1),
                        r = Marshal.ReadByte(bitmap,i+2);
                    if (r >= 251 && g >= 215 && g <= 223 && b >= 84 && b <= 92) {
                        if (y < h/2) toolbar++;
                        else dock++;
                    }
                }
            }
            return toolbar > 100 && dock > 18;
        }
        if (check == "graph") {
            // A continuous turquoise lane distinguishes history from the loading view.
            for (int y = h/4; y < h*3/4; y += 7) {
                for (int x = w/5; x < w/2; x++) {
                    int i = y*stride + x*bpp;
                    int b = Marshal.ReadByte(bitmap,i), g = Marshal.ReadByte(bitmap,i+1),
                        r = Marshal.ReadByte(bitmap,i+2);
                    if (g-r > 74 && b-r > 60 && g >= b && g-b < 32) {
                        if (++bands >= 12) return true;
                        break;
                    }
                }
            }
            return false;
        }
        if (check == "compare") {
            // Four modified files and one addition in the demo branch comparison.
            int last = -100;
            for (int y = h/4; y < h*9/10; y++) {
                for (int x = w*97/100; x < w; x++) {
                    int i = y*stride + x*bpp;
                    int b = Marshal.ReadByte(bitmap,i), g = Marshal.ReadByte(bitmap,i+1),
                        r = Marshal.ReadByte(bitmap,i+2);
                    if (r-g > 25 && g-b > 40 && r > 145) {
                        if (y-last > 6 && ++bands >= 4) return true;
                        last = y;
                        break;
                    }
                }
            }
            return false;
        }
        // The QA profile uses the default dark palette and split view.
        // Match the 11% insertion/deletion and 15% hunk tints in view/patch.rs.
        // Require wide bands of the actual row backgrounds. Font smoothing
        // can give neutral glyphs colored edges in either column.
        int green = 0, added = 0, removed = 0, header = 0, cursor = 0;
        for (int y = h/8; y < h*3/4; y += 2) {
            int add = 0, remove = 0, hunk = 0, highlight = 0;
            for (int x = w/20; x < w*76/100; x += 2) {
                int i = y*stride + x*bpp;
                int rgb = Marshal.ReadInt32(bitmap,i) & 0xffffff;
                if (x >= w*40/100) {
                    if (rgb == 0x21312f) add++;
                    int g = (rgb >> 8) & 255;
                    if (g-(rgb >> 16) > 50 && g-(rgb & 255) > 27 && g > 90) green++;
                } else if (rgb == 0x32282e) remove++;
                if (rgb == 0x2a3343) hunk++;
                if (rgb == 0x2a3d5a) highlight++;
            }
            if (add > w/10) added++;
            if (remove > w/10) removed++;
            if (hunk > w/4) header++;
            if (highlight > w/4 && header >= 5) cursor++;
        }
        bool diff = added >= 6 && green >= 12;
        bool second = diff && removed >= 5;
        switch (check) {
            case "patch": return diff;
            case "first": return diff && removed == 0 && added >= h/16;
            case "second": return second;
            case "cursor": return second && cursor >= 5;
            default: throw new ArgumentException("Unknown demo checkpoint " + check);
        }
    }
}
'@
}

function Test-VetviDemoFrame([Drawing.Bitmap]$Image, [string]$Check) {
    $rect = [Drawing.Rectangle]::new(0, 0, $Image.Width, $Image.Height)
    $pixels = $Image.LockBits($rect, [Drawing.Imaging.ImageLockMode]::ReadOnly, $Image.PixelFormat)
    try {
        $bytes = [Drawing.Image]::GetPixelFormatSize($Image.PixelFormat) / 8
        return [VetviDemoPixels]::Ready($pixels.Scan0, $pixels.Stride, $pixels.Width, $pixels.Height, $bytes, $Check)
    } finally { $Image.UnlockBits($pixels) }
}
