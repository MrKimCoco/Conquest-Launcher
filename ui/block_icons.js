// Official Minecraft 26.3 isometric block icons, default skins & character portrait renderers

export const BLOCK_ICON_SPECS = [
  { id: "conquest", name: "Conquest Crest", src: "assets/server-icon.png" },
  { id: "grass_block", name: "Grass Block", src: "assets/block-icons/grass_block.png" },
  { id: "dirt", name: "Dirt", src: "assets/block-icons/dirt.png" },
  { id: "podzol", name: "Podzol", src: "assets/block-icons/podzol.png" },
  { id: "mycelium", name: "Mycelium", src: "assets/block-icons/mycelium.png" },
  { id: "moss_block", name: "Moss Block", src: "assets/block-icons/moss_block.png" },
  { id: "stone", name: "Stone", src: "assets/block-icons/stone.png" },
  { id: "cobblestone", name: "Cobblestone", src: "assets/block-icons/cobblestone.png" },
  { id: "stone_bricks", name: "Stone Bricks", src: "assets/block-icons/stone_bricks.png" },
  { id: "andesite", name: "Andesite", src: "assets/block-icons/andesite.png" },
  { id: "diorite", name: "Diorite", src: "assets/block-icons/diorite.png" },
  { id: "deepslate", name: "Deepslate", src: "assets/block-icons/deepslate.png" },
  { id: "deepslate_bricks", name: "Deepslate Bricks", src: "assets/block-icons/deepslate_bricks.png" },
  { id: "bedrock", name: "Bedrock", src: "assets/block-icons/bedrock.png" },
  { id: "sand", name: "Sand", src: "assets/block-icons/sand.png" },
  { id: "sandstone", name: "Sandstone", src: "assets/block-icons/sandstone.png" },
  { id: "gravel", name: "Gravel", src: "assets/block-icons/gravel.png" },
  { id: "clay", name: "Clay", src: "assets/block-icons/clay.png" },
  { id: "oak_log", name: "Oak Log", src: "assets/block-icons/oak_log.png" },
  { id: "oak_planks", name: "Oak Planks", src: "assets/block-icons/oak_planks.png" },
  { id: "oak_leaves", name: "Oak Leaves", src: "assets/block-icons/oak_leaves.png" },
  { id: "spruce_log", name: "Spruce Log", src: "assets/block-icons/spruce_log.png" },
  { id: "spruce_planks", name: "Spruce Planks", src: "assets/block-icons/spruce_planks.png" },
  { id: "spruce_leaves", name: "Spruce Leaves", src: "assets/block-icons/spruce_leaves.png" },
  { id: "birch_log", name: "Birch Log", src: "assets/block-icons/birch_log.png" },
  { id: "birch_planks", name: "Birch Planks", src: "assets/block-icons/birch_planks.png" },
  { id: "birch_leaves", name: "Birch Leaves", src: "assets/block-icons/birch_leaves.png" },
  { id: "jungle_log", name: "Jungle Log", src: "assets/block-icons/jungle_log.png" },
  { id: "acacia_log", name: "Acacia Log", src: "assets/block-icons/acacia_log.png" },
  { id: "dark_oak_log", name: "Dark Oak Log", src: "assets/block-icons/dark_oak_log.png" },
  { id: "cherry_log", name: "Cherry Log", src: "assets/block-icons/cherry_log.png" },
  { id: "cherry_leaves", name: "Cherry Leaves", src: "assets/block-icons/cherry_leaves.png" },
  { id: "bamboo_block", name: "Bamboo Block", src: "assets/block-icons/bamboo_block.png" },
  { id: "crimson_stem", name: "Crimson Stem", src: "assets/block-icons/crimson_stem.png" },
  { id: "warped_stem", name: "Warped Stem", src: "assets/block-icons/warped_stem.png" },
  { id: "coal_ore", name: "Coal Ore", src: "assets/block-icons/coal_ore.png" },
  { id: "iron_ore", name: "Iron Ore", src: "assets/block-icons/iron_ore.png" },
  { id: "gold_ore", name: "Gold Ore", src: "assets/block-icons/gold_ore.png" },
  { id: "redstone_ore", name: "Redstone Ore", src: "assets/block-icons/redstone_ore.png" },
  { id: "lapis_ore", name: "Lapis Ore", src: "assets/block-icons/lapis_ore.png" },
  { id: "diamond_ore", name: "Diamond Ore", src: "assets/block-icons/diamond_ore.png" },
  { id: "emerald_ore", name: "Emerald Ore", src: "assets/block-icons/emerald_ore.png" },
  { id: "coal_block", name: "Coal Block", src: "assets/block-icons/coal_block.png" },
  { id: "iron_block", name: "Iron Block", src: "assets/block-icons/iron_block.png" },
  { id: "gold_block", name: "Gold Block", src: "assets/block-icons/gold_block.png" },
  { id: "redstone_block", name: "Redstone Block", src: "assets/block-icons/redstone_block.png" },
  { id: "lapis_block", name: "Lapis Block", src: "assets/block-icons/lapis_block.png" },
  { id: "diamond_block", name: "Diamond Block", src: "assets/block-icons/diamond_block.png" },
  { id: "emerald_block", name: "Emerald Block", src: "assets/block-icons/emerald_block.png" },
  { id: "copper_block", name: "Copper Block", src: "assets/block-icons/copper_block.png" },
  { id: "amethyst_block", name: "Amethyst Block", src: "assets/block-icons/amethyst_block.png" },
  { id: "netherite_block", name: "Netherite Block", src: "assets/block-icons/netherite_block.png" },
  { id: "crafting_table", name: "Crafting Table", src: "assets/block-icons/crafting_table.png" },
  { id: "furnace", name: "Furnace", src: "assets/block-icons/furnace.png" },
  { id: "furnace_lit", name: "Lit Furnace", src: "assets/block-icons/furnace_lit.png" },
  { id: "blast_furnace", name: "Blast Furnace", src: "assets/block-icons/blast_furnace.png" },
  { id: "bookshelf", name: "Bookshelf", src: "assets/block-icons/bookshelf.png" },
  { id: "barrel", name: "Barrel", src: "assets/block-icons/barrel.png" },
  { id: "jukebox", name: "Jukebox", src: "assets/block-icons/jukebox.png" },
  { id: "enchanting_table", name: "Enchanting Table", src: "assets/block-icons/enchanting_table.png" },
  { id: "tnt", name: "TNT", src: "assets/block-icons/tnt.png" },
  { id: "jack_o_lantern", name: "Jack o'Lantern", src: "assets/block-icons/jack_o_lantern.png" },
  { id: "melon", name: "Melon", src: "assets/block-icons/melon.png" },
  { id: "hay_block", name: "Hay Bale", src: "assets/block-icons/hay_block.png" },
  { id: "bee_nest", name: "Bee Nest", src: "assets/block-icons/bee_nest.png" },
  { id: "netherrack", name: "Netherrack", src: "assets/block-icons/netherrack.png" },
  { id: "nether_bricks", name: "Nether Bricks", src: "assets/block-icons/nether_bricks.png" },
  { id: "soul_sand", name: "Soul Sand", src: "assets/block-icons/soul_sand.png" },
  { id: "glowstone", name: "Glowstone", src: "assets/block-icons/glowstone.png" },
  { id: "magma", name: "Magma Block", src: "assets/block-icons/magma.png" },
  { id: "obsidian", name: "Obsidian", src: "assets/block-icons/obsidian.png" },
  { id: "crying_obsidian", name: "Crying Obsidian", src: "assets/block-icons/crying_obsidian.png" },
  { id: "end_stone", name: "End Stone", src: "assets/block-icons/end_stone.png" },
  { id: "bricks", name: "Bricks", src: "assets/block-icons/bricks.png" },
  { id: "prismarine", name: "Prismarine", src: "assets/block-icons/prismarine.png" },
  { id: "sea_lantern", name: "Sea Lantern", src: "assets/block-icons/sea_lantern.png" },
  { id: "packed_ice", name: "Packed Ice", src: "assets/block-icons/packed_ice.png" },
  { id: "snow", name: "Snow Block", src: "assets/block-icons/snow.png" },
  { id: "sculk", name: "Sculk", src: "assets/block-icons/sculk.png" },
  { id: "honey_block", name: "Honey Block", src: "assets/block-icons/honey_block.png" },
  { id: "command_block", name: "Command Block", src: "assets/block-icons/command_block.png" },
];

export const DEFAULT_SKIN_SPECS = [
  { id: "steve", name: "Steve", variant: "classic", src: "assets/default-skins/steve.png" },
  { id: "alex", name: "Alex", variant: "slim", src: "assets/default-skins/alex.png" },
  { id: "zuri", name: "Zuri", variant: "classic", src: "assets/default-skins/zuri.png" },
  { id: "sunny", name: "Sunny", variant: "classic", src: "assets/default-skins/sunny.png" },
  { id: "noor", name: "Noor", variant: "slim", src: "assets/default-skins/noor.png" },
  { id: "makena", name: "Makena", variant: "slim", src: "assets/default-skins/makena.png" },
  { id: "kai", name: "Kai", variant: "classic", src: "assets/default-skins/kai.png" },
  { id: "efe", name: "Efe", variant: "slim", src: "assets/default-skins/efe.png" },
  { id: "ari", name: "Ari", variant: "classic", src: "assets/default-skins/ari.png" },
];

const BLOCK_ALIAS_MAP = {
  grass: "grass_block",
  mossy_cobble: "cobblestone",
  amethyst: "amethyst_block",
  pumpkin: "jack_o_lantern",
  ice: "packed_ice",
};

export function getBlockIconUrl(blockId) {
  const raw = (blockId || "grass_block").replace(/^block:/, "");
  const clean = BLOCK_ALIAS_MAP[raw] || raw;
  const spec = BLOCK_ICON_SPECS.find((b) => b.id === clean) || BLOCK_ICON_SPECS[0];
  return spec.src;
}

export function resolveInstanceIconSrc(iconValue) {
  if (typeof iconValue === "string") {
    const trimmed = iconValue.trim();
    if (trimmed.startsWith("data:image/") || trimmed.startsWith("https://") || trimmed.startsWith("assets/")) {
      return trimmed;
    }
    if (trimmed.startsWith("block:")) {
      return getBlockIconUrl(trimmed);
    }
  }
  return getBlockIconUrl("conquest");
}

function hashStr(s) {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

const HEAD_CACHE = new Map();
const BODY_CACHE = new Map();

export function renderFallbackPlayerHead(seedName = "Steve") {
  const key = `fallback:${seedName}`;
  if (HEAD_CACHE.has(key)) return HEAD_CACHE.get(key);

  const c = document.createElement("canvas");
  c.width = 64;
  c.height = 64;
  const ctx = c.getContext("2d");
  ctx.imageSmoothingEnabled = false;

  const h = hashStr(seedName || "Steve");
  const hairColors = ["#2a1c14", "#4d2f1e", "#b52136", "#d4a63f", "#1b1d24", "#704225"];
  const hair = hairColors[h % hairColors.length];
  const eyeColors = ["#3b5bc2", "#2f9e6f", "#5e3f2b", "#d9263e"];
  const eyes = eyeColors[(h >> 3) % eyeColors.length];

  ctx.fillStyle = "#c79a74";
  ctx.fillRect(0, 0, 64, 64);
  ctx.fillStyle = "#b88964";
  ctx.fillRect(0, 48, 64, 16);
  ctx.fillRect(16, 40, 32, 8);
  ctx.fillStyle = hair;
  ctx.fillRect(0, 0, 64, 16);
  ctx.fillRect(0, 16, 8, 12);
  ctx.fillRect(56, 16, 8, 12);
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(8, 32, 8, 8);
  ctx.fillRect(48, 32, 8, 8);
  ctx.fillStyle = eyes;
  ctx.fillRect(16, 32, 8, 8);
  ctx.fillRect(40, 32, 8, 8);
  ctx.fillStyle = "#9c6d4d";
  ctx.fillRect(24, 40, 16, 8);
  ctx.fillStyle = "#6e422c";
  ctx.fillRect(24, 52, 16, 6);

  const url = c.toDataURL("image/png");
  HEAD_CACHE.set(key, url);
  return url;
}

export async function extractPlayerHeadDataUrl(skinDataUrl, seedName = "Steve") {
  if (!skinDataUrl) {
    return renderFallbackPlayerHead(seedName);
  }
  if (HEAD_CACHE.has(skinDataUrl)) {
    return HEAD_CACHE.get(skinDataUrl);
  }
  try {
    const img = await new Promise((resolve, reject) => {
      const i = new Image();
      i.onload = () => resolve(i);
      i.onerror = reject;
      i.src = skinDataUrl;
    });
    const c = document.createElement("canvas");
    c.width = 64;
    c.height = 64;
    const ctx = c.getContext("2d");
    ctx.imageSmoothingEnabled = false;
    const scale = img.width >= 128 ? 2 : 1;
    ctx.drawImage(img, 8 * scale, 8 * scale, 8 * scale, 8 * scale, 4, 4, 56, 56);
    ctx.drawImage(img, 40 * scale, 8 * scale, 8 * scale, 8 * scale, 0, 0, 64, 64);
    const url = c.toDataURL("image/png");
    HEAD_CACHE.set(skinDataUrl, url);
    return url;
  } catch {
    return renderFallbackPlayerHead(seedName);
  }
}

export async function renderFullBodySkinPortrait(skinSrc, variant = "classic") {
  const key = `${skinSrc || ""}|${variant}`;
  if (BODY_CACHE.has(key)) return BODY_CACHE.get(key);
  if (!skinSrc) return renderFallbackPlayerHead("Steve");

  try {
    const img = await new Promise((resolve, reject) => {
      const i = new Image();
      i.onload = () => resolve(i);
      i.onerror = reject;
      i.src = skinSrc;
    });

    const c = document.createElement("canvas");
    c.width = 96;
    c.height = 140;
    const ctx = c.getContext("2d");
    ctx.imageSmoothingEnabled = false;

    const s = img.width >= 128 ? 2 : 1;
    const isModern = img.height >= 64 * s;
    const armW = variant === "slim" ? 3 : 4;
    const px = 4;
    const ox = 16; // centers 16*4=64px character inside 96px
    const oy = 6;  // 32*4=128px height -> bottom at 134

    // Subtle ground contact shadow
    ctx.fillStyle = "rgba(0, 0, 0, 0.35)";
    ctx.beginPath();
    ctx.ellipse(48, 134, 24, 4, 0, 0, Math.PI * 2);
    ctx.fill();

    // Head + Hat overlay
    ctx.drawImage(img, 8 * s, 8 * s, 8 * s, 8 * s, ox + 4 * px, oy, 8 * px, 8 * px);
    ctx.drawImage(img, 40 * s, 8 * s, 8 * s, 8 * s, ox + 4 * px - 1, oy - 1, 8 * px + 2, 8 * px + 2);

    // Torso + Jacket
    ctx.drawImage(img, 20 * s, 20 * s, 8 * s, 12 * s, ox + 4 * px, oy + 8 * px, 8 * px, 12 * px);
    if (isModern) {
      ctx.drawImage(img, 20 * s, 36 * s, 8 * s, 12 * s, ox + 4 * px, oy + 8 * px, 8 * px, 12 * px);
    }

    // Right arm (viewer's left)
    const rArmX = variant === "slim" ? ox + 1 * px : ox;
    ctx.drawImage(img, 44 * s, 20 * s, armW * s, 12 * s, rArmX, oy + 8 * px, armW * px, 12 * px);
    if (isModern) {
      ctx.drawImage(img, 44 * s, 36 * s, armW * s, 12 * s, rArmX, oy + 8 * px, armW * px, 12 * px);
    }

    // Left arm (viewer's right)
    const lArmX = ox + 12 * px;
    if (isModern) {
      ctx.drawImage(img, 36 * s, 52 * s, armW * s, 12 * s, lArmX, oy + 8 * px, armW * px, 12 * px);
      ctx.drawImage(img, 52 * s, 52 * s, armW * s, 12 * s, lArmX, oy + 8 * px, armW * px, 12 * px);
    } else {
      ctx.save();
      ctx.translate(lArmX + armW * px, oy + 8 * px);
      ctx.scale(-1, 1);
      ctx.drawImage(img, 44 * s, 20 * s, armW * s, 12 * s, 0, 0, armW * px, 12 * px);
      ctx.restore();
    }

    // Right leg (viewer's left)
    ctx.drawImage(img, 4 * s, 20 * s, 4 * s, 12 * s, ox + 4 * px, oy + 20 * px, 4 * px, 12 * px);
    if (isModern) {
      ctx.drawImage(img, 4 * s, 36 * s, 4 * s, 12 * s, ox + 4 * px, oy + 20 * px, 4 * px, 12 * px);
    }

    // Left leg (viewer's right)
    if (isModern) {
      ctx.drawImage(img, 20 * s, 52 * s, 4 * s, 12 * s, ox + 8 * px, oy + 20 * px, 4 * px, 12 * px);
      ctx.drawImage(img, 4 * s, 52 * s, 4 * s, 12 * s, ox + 8 * px, oy + 20 * px, 4 * px, 12 * px);
    } else {
      ctx.save();
      ctx.translate(ox + 12 * px, oy + 20 * px);
      ctx.scale(-1, 1);
      ctx.drawImage(img, 4 * s, 20 * s, 4 * s, 12 * s, 0, 0, 4 * px, 12 * px);
      ctx.restore();
    }

    const url = c.toDataURL("image/png");
    BODY_CACHE.set(key, url);
    return url;
  } catch {
    return renderFallbackPlayerHead("Steve");
  }
}

export function renderDefaultFullSkinDataUrl(seedName = "Conquest") {
  const key = `fullskin:${seedName}`;
  if (HEAD_CACHE.has(key)) return HEAD_CACHE.get(key);

  const c = document.createElement("canvas");
  c.width = 64;
  c.height = 64;
  const ctx = c.getContext("2d");
  ctx.imageSmoothingEnabled = false;

  const h = hashStr(seedName || "Conquest");
  const hairColors = ["#2a1c14", "#4d2f1e", "#b52136", "#d4a63f", "#1b1d24", "#704225"];
  const hair = hairColors[h % hairColors.length];
  const eyeColors = ["#3b5bc2", "#2f9e6f", "#5e3f2b", "#d9263e"];
  const eyes = eyeColors[(h >> 3) % eyeColors.length];

  const skinTone = "#c79a74";
  const skinShade = "#b88964";
  const tunic = "#b91c2e";
  const tunicDark = "#8f1222";
  const emblem = "#f3f3f6";
  const pants = "#23232c";
  const boots = "#141418";

  ctx.fillStyle = hair;
  ctx.fillRect(8, 0, 8, 8);
  ctx.fillRect(0, 8, 32, 3);
  ctx.fillRect(24, 11, 8, 5);
  ctx.fillStyle = skinTone;
  ctx.fillRect(16, 0, 8, 8);
  ctx.fillRect(8, 10, 8, 6);
  ctx.fillRect(0, 11, 8, 5);
  ctx.fillRect(16, 11, 8, 5);
  ctx.fillStyle = hair;
  ctx.fillRect(8, 8, 8, 2);
  ctx.fillRect(8, 10, 1, 2);
  ctx.fillRect(15, 10, 1, 2);
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(9, 12, 1, 1);
  ctx.fillRect(14, 12, 1, 1);
  ctx.fillStyle = eyes;
  ctx.fillRect(10, 12, 1, 1);
  ctx.fillRect(13, 12, 1, 1);
  ctx.fillStyle = skinShade;
  ctx.fillRect(11, 13, 2, 1);
  ctx.fillStyle = "#6e422c";
  ctx.fillRect(11, 14, 2, 1);

  ctx.fillStyle = tunic;
  ctx.fillRect(16, 16, 24, 16);
  ctx.fillStyle = tunicDark;
  ctx.fillRect(16, 29, 24, 3);
  ctx.fillRect(28, 16, 12, 4);
  ctx.fillStyle = emblem;
  ctx.fillRect(23, 22, 2, 5);
  ctx.fillRect(22, 24, 4, 1);

  ctx.fillStyle = tunicDark;
  ctx.fillRect(40, 16, 16, 9);
  ctx.fillRect(32, 48, 16, 9);
  ctx.fillStyle = skinTone;
  ctx.fillRect(40, 25, 16, 7);
  ctx.fillRect(32, 57, 16, 7);

  ctx.fillStyle = pants;
  ctx.fillRect(0, 16, 16, 12);
  ctx.fillRect(16, 48, 16, 12);
  ctx.fillStyle = boots;
  ctx.fillRect(0, 28, 16, 4);
  ctx.fillRect(16, 60, 16, 4);

  const url = c.toDataURL("image/png");
  HEAD_CACHE.set(key, url);
  return url;
}

const CAPE_THUMB_CACHE = new Map();

export async function renderCapeFrontThumbnail(capeDataUrl) {
  if (!capeDataUrl) return "";
  if (CAPE_THUMB_CACHE.has(capeDataUrl)) return CAPE_THUMB_CACHE.get(capeDataUrl);
  try {
    const img = await new Promise((resolve, reject) => {
      const i = new Image();
      i.onload = () => resolve(i);
      i.onerror = reject;
      i.src = capeDataUrl;
    });
    const c = document.createElement("canvas");
    c.width = 50;
    c.height = 80;
    const ctx = c.getContext("2d");
    ctx.imageSmoothingEnabled = false;
    const s = Math.max(1, img.width / 64);
    ctx.drawImage(img, 1 * s, 1 * s, 10 * s, 16 * s, 0, 0, 50, 80);
    const out = c.toDataURL("image/png");
    CAPE_THUMB_CACHE.set(capeDataUrl, out);
    return out;
  } catch {
    return "";
  }
}
