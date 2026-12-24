"""The AVIF test files, drawn here (no picture from a site): python3 make_fixtures.py OUT_DIR

Needs Pillow 11.2+ with AVIF. Each file is a few colour blocks so a decoder's output can be sampled
at block centres and compared with Chrome 148's (tools/parity_oracle/avif_log.mjs).
  basic.avif        64x36, 8 bit, opaque, 4:4:4: red | green / blue | white
  alpha.avif        the same with alpha 255 | 128 / 64 | 0
  alpha_premul.avif alpha.avif's pixels, stored premultiplied
  orient6.avif      basic.avif's blocks stored rotated, irot/imir from EXIF orientation 6
  orient2.avif      the same for orientation 2 (mirrored)
  anim.avif         a 2-frame sequence (avis): basic, then its colours inverted
  tall.avif         16x2000, for the size and timing checks
  icc_p3.avif       mid-tone blocks tagged with an ICC profile built here (Display P3 primaries,
                    gamma 2.2): the same numbers must come out as other sRGB colours
  deep10.avif       basic.avif's blocks, 10 bit 4:2:0, written by ffmpeg with libsvtav1 (Pillow and
                    ImageIO write 8 bit only); skipped without ffmpeg
  trail8.avif       basic.avif with 8 zero bytes after its last box
"""
import shutil, struct, subprocess, sys, pathlib
from PIL import Image


def s15(v):
    return struct.pack(">i", round(v * 65536))


def icc_matrix_profile(primaries_xyz, white_xyz, gamma):
    """A minimal ICC v2 RGB display profile: wtpt, rXYZ/gXYZ/bXYZ (D50), one gamma curve, desc."""
    def xyz(v):
        return b"XYZ " + b"\0" * 4 + b"".join(s15(c) for c in v)
    curve = b"curv" + b"\0" * 4 + struct.pack(">IH", 1, round(gamma * 256)) + b"\0\0"
    text = b"HiWave test P3"
    desc = b"desc" + b"\0" * 4 + struct.pack(">I", len(text) + 1) + text + b"\0" + b"\0" * 8 + b"\0" * 3 + b"\0" * 67
    tags = [(b"desc", desc), (b"wtpt", xyz(white_xyz)), (b"rXYZ", xyz(primaries_xyz[0])), (b"gXYZ", xyz(primaries_xyz[1])),
            (b"bXYZ", xyz(primaries_xyz[2])), (b"rTRC", curve), (b"gTRC", curve), (b"bTRC", curve)]
    offset, table, data = 128 + 4 + 12 * len(tags), b"", b""
    for sig, body in tags:
        while (offset + len(data)) % 4:
            data += b"\0"
        table += sig + struct.pack(">II", offset + len(data), len(body))
        data += body
    size = offset + len(data)
    header = struct.pack(">I", size) + b"\0" * 4 + struct.pack(">I", 0x02100000) + b"mntrRGB XYZ " + b"\0" * 12 + b"acsp" + b"\0" * 28
    header += s15(0.9642) + s15(1.0) + s15(0.8249) + b"\0" * 48
    return header + struct.pack(">I", len(tags)) + table + data


# Display P3 primaries adapted to D50 (as Apple's Display P3 profile lists them).
P3_D50 = [(0.515102, 0.241182, -0.001050), (0.291965, 0.692236, 0.041882), (0.157153, 0.066582, 0.784073)]
D50 = (0.9642, 1.0, 0.8249)

out = pathlib.Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
W, H = 64, 36
COLOURS = [(255, 0, 0), (0, 160, 0), (0, 0, 255), (255, 255, 255)]
# Inside sRGB as well, so a profile that is ignored shows.
MID = [(200, 100, 50), (60, 170, 90), (70, 90, 200), (128, 128, 128)]


def blocks(alpha=(255, 255, 255, 255), w=W, h=H, colours=COLOURS):
    im = Image.new("RGBA", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            i = (1 if x >= w // 2 else 0) + (2 if y >= h // 2 else 0)
            px[x, y] = colours[i] + (alpha[i],)
    return im


def save(im, name, **kw):
    im.save(out / name, "AVIF", quality=100, subsampling="4:4:4", **kw)
    print(name, (out / name).stat().st_size, "bytes")


save(blocks().convert("RGB"), "basic.avif")
save(blocks((255, 128, 64, 0)), "alpha.avif")
save(blocks((255, 128, 64, 0)), "alpha_premul.avif", alpha_premultiplied=True)
for o in (6, 2):
    # Stored so that applying orientation `o` gives the upright blocks.
    up = blocks().convert("RGB")
    stored = up.transpose(Image.Transpose.ROTATE_90) if o == 6 else up.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
    exif = Image.Exif(); exif[0x0112] = o
    save(stored, "orient%d.avif" % o, exif=exif.tobytes())
inv = Image.eval(blocks().convert("RGB"), lambda v: 255 - v)
blocks().convert("RGB").save(out / "anim.avif", "AVIF", save_all=True, append_images=[inv], duration=[200, 200], quality=100, subsampling="4:4:4")
print("anim.avif", (out / "anim.avif").stat().st_size, "bytes")
save(blocks(w=16, h=2000).convert("RGB"), "tall.avif")
save(blocks(colours=MID).convert("RGB"), "icc_p3.avif", icc_profile=icc_matrix_profile(P3_D50, D50, 2.2))
(out / "trail8.avif").write_bytes((out / "basic.avif").read_bytes() + bytes(8))
print("trail8.avif", (out / "trail8.avif").stat().st_size, "bytes")
if shutil.which("ffmpeg"):
    src = out / "deep10-source.png"
    blocks().convert("RGB").save(src)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", str(src), "-c:v", "libsvtav1", "-pix_fmt", "yuv420p10le",
                    "-crf", "4", "-frames:v", "1", "-f", "avif", str(out / "deep10.avif")], check=True)
    src.unlink()
    print("deep10.avif", (out / "deep10.avif").stat().st_size, "bytes")
