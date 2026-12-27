"""生成 SDForge 应用图标。

步骤：
1. 调用 sdforge-cli 用 SDForge 自带的软件渲染器渲染示例模型（陶土橙 · 实体着色 · 无网格）；
2. 裁掉左下角的坐标轴方向标，居中裁成正方形，加圆角透明遮罩；
3. 写出 assets/icon.ico（多尺寸）与 assets/icon_128.rgba（128×128 原始 RGBA，供 egui 窗口图标）。

用法（在项目根目录执行）：
    python scripts/gen_icon.py
"""

from pathlib import Path
import subprocess
import sys

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "target" / "icon"
CLI = ROOT / "target" / "debug" / "sdforge-cli.exe"
CLI_REL = ROOT / "target" / "release" / "sdforge-cli.exe"


def render(size: int = 640) -> Path:
    cli = CLI if CLI.is_file() else CLI_REL
    if not cli.is_file():
        sys.exit("找不到 sdforge-cli.exe，请先运行 cargo build --bin sdforge-cli")
    WORK.mkdir(parents=True, exist_ok=True)
    out = WORK / "base.png"
    cmd = [
        str(cli), "build", str(ROOT / "examples" / "01_hello.geo"),
        "-o", str(WORK / "base.stl"),
        "--res", "180",
        "--preview", str(out),
        "--width", str(size), "--height", str(size),
        "--material", "0", "--mode", "solid", "--no-grid",
        "--pitch", "30", "--yaw=-50",
    ]
    subprocess.run(cmd, check=True, cwd=str(ROOT), stdout=subprocess.DEVNULL)
    return out


def rounded_mask(size: int, radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(mask)
    d.rounded_rectangle([0, 0, size - 1, size - 1], radius=radius, fill=255)
    return mask


def main() -> None:
    base = Image.open(render(640)).convert("RGB")
    # 640 渲染图里模型居中；左下角方向标在 (0..70, 570..640)，裁掉左侧与底部边缘
    box = (62, 24, 574, 536)  # 512×512
    sq = base.crop(box).resize((512, 512), Image.LANCZOS)
    rgba = sq.convert("RGBA")
    rgba.putalpha(rounded_mask(512, 116))

    assets = ROOT / "assets"
    assets.mkdir(exist_ok=True)

    # 多尺寸 ICO
    ico_path = assets / "icon.ico"
    rgba.save(ico_path, format="ICO", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])

    # 128×128 原始 RGBA（egui 窗口图标）
    icon128 = rgba.resize((128, 128), Image.LANCZOS)
    (assets / "icon_128.rgba").write_bytes(icon128.tobytes())

    # 预览图（文档用）
    docs = ROOT / "docs"
    docs.mkdir(exist_ok=True)
    rgba.resize((256, 256), Image.LANCZOS).save(docs / "icon_preview.png")

    print("写出", ico_path, "与", assets / "icon_128.rgba")


if __name__ == "__main__":
    main()