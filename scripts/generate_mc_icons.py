"""Extract official Minecraft block textures from 26.3.jar and render 80 crisp 96x96 isometric block PNGs."""

from __future__ import annotations

import io
import os
import zipfile
from pathlib import Path
from PIL import Image, ImageDraw, ImageEnhance

SCRIPT_DIR = Path(__file__).resolve().parent
LAUNCHER_DIR = SCRIPT_DIR.parent
OUT_DIR = LAUNCHER_DIR / "ui" / "assets" / "block-icons"
SKINS_OUT_DIR = LAUNCHER_DIR / "ui" / "assets" / "default-skins"

DEFAULT_SKINS = [
    ("steve", "assets/minecraft/textures/entity/player/wide/steve.png"),
    ("alex", "assets/minecraft/textures/entity/player/slim/alex.png"),
    ("zuri", "assets/minecraft/textures/entity/player/wide/zuri.png"),
    ("sunny", "assets/minecraft/textures/entity/player/wide/sunny.png"),
    ("noor", "assets/minecraft/textures/entity/player/slim/noor.png"),
    ("makena", "assets/minecraft/textures/entity/player/slim/makena.png"),
    ("kai", "assets/minecraft/textures/entity/player/wide/kai.png"),
    ("efe", "assets/minecraft/textures/entity/player/slim/efe.png"),
    ("ari", "assets/minecraft/textures/entity/player/wide/ari.png"),
]

CANDIDATE_JARS = [
    Path(os.environ.get("APPDATA", "")) / "ConquestLauncher" / "meta" / "versions" / "26.3" / "26.3.jar",
    Path(os.environ.get("APPDATA", "")) / ".minecraft" / "versions" / "26.3" / "26.3.jar",
]

# 80 curated iconic Minecraft blocks: (id, display_name, spec_dict)
BLOCK_SPECS = [
    ("grass_block", "Grass Block", {"top": "grass_block_top", "left": "grass_block_side", "right": "grass_block_side", "grass": True}),
    ("dirt", "Dirt", {"all": "dirt"}),
    ("podzol", "Podzol", {"top": "podzol_top", "side": "podzol_side"}),
    ("mycelium", "Mycelium", {"top": "mycelium_top", "side": "mycelium_side"}),
    ("moss_block", "Moss Block", {"all": "moss_block"}),
    ("stone", "Stone", {"all": "stone"}),
    ("cobblestone", "Cobblestone", {"all": "cobblestone"}),
    ("stone_bricks", "Stone Bricks", {"all": "stone_bricks"}),
    ("andesite", "Andesite", {"all": "andesite"}),
    ("diorite", "Diorite", {"all": "diorite"}),
    ("deepslate", "Deepslate", {"top": "deepslate_top", "side": "deepslate"}),
    ("deepslate_bricks", "Deepslate Bricks", {"all": "deepslate_bricks"}),
    ("bedrock", "Bedrock", {"all": "bedrock"}),
    ("sand", "Sand", {"all": "sand"}),
    ("sandstone", "Sandstone", {"top": "sandstone_top", "side": "sandstone"}),
    ("gravel", "Gravel", {"all": "gravel"}),
    ("clay", "Clay", {"all": "clay"}),
    ("oak_log", "Oak Log", {"top": "oak_log_top", "side": "oak_log"}),
    ("oak_planks", "Oak Planks", {"all": "oak_planks"}),
    ("oak_leaves", "Oak Leaves", {"all": "oak_leaves", "tint": (89, 174, 48), "underlay": (24, 48, 14)}),
    ("spruce_log", "Spruce Log", {"top": "spruce_log_top", "side": "spruce_log"}),
    ("spruce_planks", "Spruce Planks", {"all": "spruce_planks"}),
    ("spruce_leaves", "Spruce Leaves", {"all": "spruce_leaves", "tint": (72, 118, 60), "underlay": (18, 34, 18)}),
    ("birch_log", "Birch Log", {"top": "birch_log_top", "side": "birch_log"}),
    ("birch_planks", "Birch Planks", {"all": "birch_planks"}),
    ("birch_leaves", "Birch Leaves", {"all": "birch_leaves", "tint": (107, 169, 65), "underlay": (28, 48, 18)}),
    ("jungle_log", "Jungle Log", {"top": "jungle_log_top", "side": "jungle_log"}),
    ("acacia_log", "Acacia Log", {"top": "acacia_log_top", "side": "acacia_log"}),
    ("dark_oak_log", "Dark Oak Log", {"top": "dark_oak_log_top", "side": "dark_oak_log"}),
    ("cherry_log", "Cherry Log", {"top": "cherry_log_top", "side": "cherry_log"}),
    ("cherry_leaves", "Cherry Leaves", {"all": "cherry_leaves", "underlay": (90, 42, 58)}),
    ("bamboo_block", "Bamboo Block", {"top": "bamboo_block_top", "side": "bamboo_block"}),
    ("crimson_stem", "Crimson Stem", {"top": "crimson_stem_top", "side": "crimson_stem"}),
    ("warped_stem", "Warped Stem", {"top": "warped_stem_top", "side": "warped_stem"}),
    ("coal_ore", "Coal Ore", {"all": "coal_ore"}),
    ("iron_ore", "Iron Ore", {"all": "iron_ore"}),
    ("gold_ore", "Gold Ore", {"all": "gold_ore"}),
    ("redstone_ore", "Redstone Ore", {"all": "redstone_ore"}),
    ("lapis_ore", "Lapis Ore", {"all": "lapis_ore"}),
    ("diamond_ore", "Diamond Ore", {"all": "diamond_ore"}),
    ("emerald_ore", "Emerald Ore", {"all": "emerald_ore"}),
    ("coal_block", "Coal Block", {"all": "coal_block"}),
    ("iron_block", "Iron Block", {"all": "iron_block"}),
    ("gold_block", "Gold Block", {"all": "gold_block"}),
    ("redstone_block", "Redstone Block", {"all": "redstone_block"}),
    ("lapis_block", "Lapis Block", {"all": "lapis_block"}),
    ("diamond_block", "Diamond Block", {"all": "diamond_block"}),
    ("emerald_block", "Emerald Block", {"all": "emerald_block"}),
    ("copper_block", "Copper Block", {"all": "copper_block"}),
    ("amethyst_block", "Amethyst Block", {"all": "amethyst_block"}),
    ("netherite_block", "Netherite Block", {"all": "netherite_block"}),
    ("crafting_table", "Crafting Table", {"top": "crafting_table_top", "left": "crafting_table_front", "right": "crafting_table_side"}),
    ("furnace", "Furnace", {"top": "furnace_top", "left": "furnace_front", "right": "furnace_side"}),
    ("furnace_lit", "Lit Furnace", {"top": "furnace_top", "left": "furnace_front_on", "right": "furnace_side"}),
    ("blast_furnace", "Blast Furnace", {"top": "blast_furnace_top", "left": "blast_furnace_front_on", "right": "blast_furnace_side"}),
    ("bookshelf", "Bookshelf", {"top": "oak_planks", "side": "bookshelf"}),
    ("barrel", "Barrel", {"top": "barrel_top", "side": "barrel_side"}),
    ("jukebox", "Jukebox", {"top": "jukebox_top", "side": "jukebox_side"}),
    ("enchanting_table", "Enchanting Table", {"top": "enchanting_table_top", "side": "enchanting_table_side"}),
    ("tnt", "TNT", {"top": "tnt_top", "side": "tnt_side"}),
    ("jack_o_lantern", "Jack o'Lantern", {"top": "pumpkin_top", "left": "jack_o_lantern", "right": "pumpkin_side"}),
    ("melon", "Melon", {"top": "melon_top", "side": "melon_side"}),
    ("hay_block", "Hay Bale", {"top": "hay_block_top", "side": "hay_block_side"}),
    ("bee_nest", "Bee Nest", {"top": "bee_nest_top", "left": "bee_nest_front_honey", "right": "bee_nest_side"}),
    ("netherrack", "Netherrack", {"all": "netherrack"}),
    ("nether_bricks", "Nether Bricks", {"all": "nether_bricks"}),
    ("soul_sand", "Soul Sand", {"all": "soul_sand"}),
    ("glowstone", "Glowstone", {"all": "glowstone"}),
    ("magma", "Magma Block", {"all": "magma"}),
    ("obsidian", "Obsidian", {"all": "obsidian"}),
    ("crying_obsidian", "Crying Obsidian", {"all": "crying_obsidian"}),
    ("end_stone", "End Stone", {"all": "end_stone"}),
    ("bricks", "Bricks", {"all": "bricks"}),
    ("prismarine", "Prismarine", {"all": "prismarine"}),
    ("sea_lantern", "Sea Lantern", {"all": "sea_lantern"}),
    ("packed_ice", "Packed Ice", {"all": "packed_ice"}),
    ("snow", "Snow Block", {"all": "snow"}),
    ("sculk", "Sculk", {"all": "sculk"}),
    ("honey_block", "Honey Block", {"top": "honey_block_top", "side": "honey_block_side"}),
    ("command_block", "Command Block", {"top": "command_block_side", "left": "command_block_front", "right": "command_block_side"}),
]


def load_tex(zf: zipfile.ZipFile, name: str) -> Image.Image:
    raw = zf.read(f"assets/minecraft/textures/block/{name}.png")
    img = Image.open(io.BytesIO(raw)).convert("RGBA")
    if img.height > img.width:
        img = img.crop((0, 0, img.width, img.width))
    return img


def multiply_rgb(img: Image.Image, rgb: tuple[int, int, int]) -> Image.Image:
    r, g, b, a = img.split()
    mr = r.point(lambda p: (p * rgb[0]) // 255)
    mg = g.point(lambda p: (p * rgb[1]) // 255)
    mb = b.point(lambda p: (p * rgb[2]) // 255)
    return Image.merge("RGBA", (mr, mg, mb, a))


def apply_underlay(img: Image.Image, underlay_rgb: tuple[int, int, int]) -> Image.Image:
    bg = Image.new("RGBA", img.size, underlay_rgb + (255,))
    return Image.alpha_composite(bg, img)


def build_faces(zf: zipfile.ZipFile, spec: dict) -> tuple[Image.Image, Image.Image, Image.Image]:
    if spec.get("grass"):
        top = multiply_rgb(load_tex(zf, "grass_block_top"), (121, 192, 90))
        side_base = load_tex(zf, "grass_block_side")
        side_overlay = multiply_rgb(load_tex(zf, "grass_block_side_overlay"), (121, 192, 90))
        side = Image.alpha_composite(side_base, side_overlay)
        return top, side, side.copy()

    if "all" in spec:
        tex = load_tex(zf, spec["all"])
        if "tint" in spec:
            tex = multiply_rgb(tex, spec["tint"])
        if "underlay" in spec:
            tex = apply_underlay(tex, spec["underlay"])
        return tex, tex.copy(), tex.copy()

    top = load_tex(zf, spec["top"])
    left_name = spec.get("left") or spec.get("side")
    right_name = spec.get("right") or spec.get("side")
    left = load_tex(zf, left_name)
    right = load_tex(zf, right_name)
    return top, left, right


def shade_brightness(img: Image.Image, factor: float) -> Image.Image:
    r, g, b, a = img.split()
    rgb_img = Image.merge("RGB", (r, g, b))
    darkened = ImageEnhance.Brightness(rgb_img).enhance(factor)
    dr, dg, db = darkened.split()
    return Image.merge("RGBA", (dr, dg, db, a))


def render_isometric_block(top: Image.Image, left: Image.Image, right: Image.Image) -> Image.Image:
    size = 256
    cx = 128.0
    top_y = 26.0
    rx = 92.0
    ry = 46.0
    bh = 110.0

    def project(src: Image.Image, coeffs: tuple[float, float, float, float, float, float], poly: list[tuple[float, float]]) -> Image.Image:
        warped = src.transform(
            (size, size),
            Image.Transform.AFFINE,
            coeffs,
            resample=Image.Resampling.NEAREST,
        )
        mask = Image.new("L", (size, size), 0)
        ImageDraw.Draw(mask).polygon(poly, fill=255)
        r, g, b, a = warped.split()
        masked_a = Image.composite(a, Image.new("L", (size, size), 0), mask)
        return Image.merge("RGBA", (r, g, b, masked_a))

    w_t = float(top.width)
    top_coeffs = (
        w_t / (2.0 * rx),
        w_t / (2.0 * ry),
        -0.5 * w_t * (cx / rx + top_y / ry),
        -w_t / (2.0 * rx),
        w_t / (2.0 * ry),
        0.5 * w_t * (cx / rx - top_y / ry),
    )
    top_poly = [
        (cx, top_y),
        (cx + rx, top_y + ry),
        (cx, top_y + 2.0 * ry + 1.0),
        (cx - rx, top_y + ry),
    ]

    w_l = float(left.width)
    left_coeffs = (
        w_l / rx,
        0.0,
        -(w_l / rx) * (cx - rx),
        -(w_l * ry) / (rx * bh),
        w_l / bh,
        (w_l * ry * (cx - rx)) / (rx * bh) - (w_l * (top_y + ry)) / bh,
    )
    left_poly = [
        (cx - rx, top_y + ry),
        (cx + 1.0, top_y + 2.0 * ry),
        (cx + 1.0, top_y + 2.0 * ry + bh),
        (cx - rx, top_y + ry + bh),
    ]

    w_r = float(right.width)
    right_coeffs = (
        w_r / rx,
        0.0,
        -(w_r / rx) * cx,
        (w_r * ry) / (rx * bh),
        w_r / bh,
        -(w_r * ry * cx) / (rx * bh) - (w_r * (top_y + 2.0 * ry)) / bh,
    )
    right_poly = [
        (cx - 1.0, top_y + 2.0 * ry),
        (cx + rx, top_y + ry),
        (cx + rx, top_y + ry + bh),
        (cx - 1.0, top_y + 2.0 * ry + bh),
    ]

    top_layer = project(shade_brightness(top, 1.02), top_coeffs, top_poly)
    left_layer = project(shade_brightness(left, 0.84), left_coeffs, left_poly)
    right_layer = project(shade_brightness(right, 0.66), right_coeffs, right_poly)

    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    canvas = Image.alpha_composite(canvas, left_layer)
    canvas = Image.alpha_composite(canvas, right_layer)
    canvas = Image.alpha_composite(canvas, top_layer)
    return canvas.resize((64, 64), Image.Resampling.LANCZOS)


def main() -> None:
    jar_path = next((p for p in CANDIDATE_JARS if p.is_file()), None)
    if jar_path is None:
        raise FileNotFoundError(f"Vanilla 26.3.jar not found in {CANDIDATE_JARS}")

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    SKINS_OUT_DIR.mkdir(parents=True, exist_ok=True)
    for old_png in OUT_DIR.glob("*.png"):
        old_png.unlink()
    for old_skin in SKINS_OUT_DIR.glob("*.png"):
        old_skin.unlink()

    assert len(BLOCK_SPECS) >= 80, f"Expected >= 80 specs, got {len(BLOCK_SPECS)}"
    specs = BLOCK_SPECS[:80]

    with zipfile.ZipFile(jar_path, "r") as zf:
        for block_id, _name, spec in specs:
            top, left, right = build_faces(zf, spec)
            out_img = render_isometric_block(top, left, right)
            out_img.save(OUT_DIR / f"{block_id}.png", "PNG", optimize=True)

        for skin_id, zip_entry in DEFAULT_SKINS:
            raw_skin = zf.read(zip_entry)
            (SKINS_OUT_DIR / f"{skin_id}.png").write_bytes(raw_skin)

    print(
        f"Generated {len(specs)} 64x64 block icons in {OUT_DIR} and "
        f"{len(DEFAULT_SKINS)} default skins in {SKINS_OUT_DIR}"
    )


if __name__ == "__main__":
    main()
