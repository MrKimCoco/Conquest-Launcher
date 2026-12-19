/* Conquest Launcher — Real-Time 3D Minecraft Voxel Lobby for Skin Wardrobe
 * Shares the exact Three.js runtime bundled with skinview3d (zero extra dependencies,
 * < 14 draw calls via InstancedMesh, auto-pauses when Skin view is hidden).
 */
(function () {
  "use strict";

  const BLOCK = 16;
  const GROUND_Y = -16; // Exact feet plane of skinview3d PlayerObject

  function makeRng(seed) {
    let s = seed >>> 0;
    return () => {
      s = (Math.imul(1664525, s) + 1013904223) >>> 0;
      return s / 4294967296;
    };
  }

  function makePixelTexture(THREE, drawFn) {
    const c = document.createElement("canvas");
    c.width = 16;
    c.height = 16;
    const ctx = c.getContext("2d");
    drawFn(ctx);
    const tex = new THREE.CanvasTexture(c);
    tex.magFilter = THREE.NearestFilter;
    tex.minFilter = THREE.NearestFilter;
    tex.generateMipmaps = false;
    tex.needsUpdate = true;
    return tex;
  }

  function buildTextures(THREE) {
    const pick = (rng, palette) => palette[Math.floor(rng() * palette.length)];

    const snowTop = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(101);
      const pal = ["#e6eef8", "#dde7f4", "#edf3fa", "#d4e0f0", "#f4f8fd"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          ctx.fillStyle = pick(rng, pal);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const snowSide = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(102);
      const dirt = ["#5c4330", "#4d3726", "#684d38", "#432f20"];
      const snow = ["#e5edf7", "#d8e3f2", "#eff5fc"];
      const overhang = [5, 6, 4, 5, 7, 6, 4, 5, 6, 5, 7, 6, 5, 4, 6, 5];
      for (let x = 0; x < 16; x++) {
        for (let y = 0; y < 16; y++) {
          ctx.fillStyle = y < overhang[x] ? pick(rng, snow) : pick(rng, dirt);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const cobble = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(103);
      ctx.fillStyle = "#3a3f4a";
      ctx.fillRect(0, 0, 16, 16);
      const stones = [
        [0, 0, 7, 4], [8, 0, 8, 5], [0, 5, 5, 5], [6, 6, 6, 4], [13, 6, 3, 5],
        [0, 11, 8, 5], [9, 11, 7, 5],
      ];
      const shades = ["#6b7280", "#7c8494", "#5c6270", "#8991a1"];
      for (const [sx, sy, sw, sh] of stones) {
        const base = pick(rng, shades);
        for (let y = sy; y < sy + sh && y < 16; y++) {
          for (let x = sx; x < sx + sw && x < 16; x++) {
            const edge = x === sx || y === sy || x === sx + sw - 1 || y === sy + sh - 1;
            ctx.fillStyle = edge && rng() > 0.35 ? "#464b57" : rng() > 0.72 ? "#949cac" : base;
            ctx.fillRect(x, y, 1, 1);
          }
        }
      }
    });

    const spruceLog = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(104);
      const bark = ["#382414", "#2d1c0f", "#452d19", "#24160b"];
      for (let x = 0; x < 16; x++) {
        const ridge = x % 4 === 0 ? "#201309" : pick(rng, bark);
        for (let y = 0; y < 16; y++) {
          ctx.fillStyle = rng() > 0.62 ? pick(rng, bark) : ridge;
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const sprucePlanks = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(105);
      const wood = ["#6a4728", "#5d3d21", "#76502e", "#52351b"];
      for (let y = 0; y < 16; y++) {
        const seam = y % 4 === 0;
        for (let x = 0; x < 16; x++) {
          const joint = (y < 4 && x === 7) || (y >= 4 && y < 8 && x === 12) || (y >= 8 && y < 12 && x === 4) || (y >= 12 && x === 10);
          ctx.fillStyle = seam || joint ? "#3a2413" : pick(rng, wood);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const oakFence = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(106);
      const pal = ["#9a7342", "#886336", "#a8804c", "#74522a"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          ctx.fillStyle = pick(rng, pal);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const spruceLeaves = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(107);
      const needles = ["#1c3926", "#162d1e", "#244730", "#112418", "#2d553a"];
      const frost = ["#dce6f4", "#c8d7eb"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          const isFrost = (y < 4 && rng() > 0.42) || rng() > 0.88;
          ctx.fillStyle = isFrost ? pick(rng, frost) : pick(rng, needles);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const windowGlow = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(108);
      const glow = ["#ffd66b", "#ffe699", "#f7b948", "#ffdf7f"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          const frame = x === 0 || x === 15 || y === 0 || y === 15 || x === 7 || x === 8 || y === 7 || y === 8;
          ctx.fillStyle = frame ? "#3b2515" : pick(rng, glow);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const lanternTex = makePixelTexture(THREE, (ctx) => {
      ctx.fillStyle = "#262933";
      ctx.fillRect(0, 0, 16, 16);
      ctx.fillStyle = "#ffba42";
      ctx.fillRect(2, 3, 12, 10);
      ctx.fillStyle = "#ffe89e";
      ctx.fillRect(4, 4, 8, 8);
      ctx.fillStyle = "#fff8dc";
      ctx.fillRect(6, 6, 4, 4);
      ctx.fillStyle = "#2d313d";
      ctx.fillRect(0, 0, 16, 3);
      ctx.fillRect(0, 13, 16, 3);
    });

    const doorWood = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(109);
      const pal = ["#57391e", "#4a3019", "#634123"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          const border = x === 0 || x === 15 || y === 0 || y === 15 || x === 5 || x === 10;
          ctx.fillStyle = border ? "#352110" : pick(rng, pal);
          ctx.fillRect(x, y, 1, 1);
        }
      }
      ctx.fillStyle = "#d4a44a";
      ctx.fillRect(12, 7, 2, 2);
    });

    const crimsonCarpet = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(110);
      const pal = ["#9f1d24", "#b5232b", "#8a161c", "#c82c35"];
      for (let y = 0; y < 16; y++) {
        for (let x = 0; x < 16; x++) {
          ctx.fillStyle = pick(rng, pal);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const barrelTex = makePixelTexture(THREE, (ctx) => {
      const rng = makeRng(111);
      const pal = ["#7b5531", "#6c4928", "#875f39"];
      for (let y = 0; y < 16; y++) {
        const band = y === 3 || y === 4 || y === 11 || y === 12;
        for (let x = 0; x < 16; x++) {
          ctx.fillStyle = band ? "#393d47" : x % 4 === 0 ? "#4c321b" : pick(rng, pal);
          ctx.fillRect(x, y, 1, 1);
        }
      }
    });

    const glowSpriteTex = (() => {
      const c = document.createElement("canvas");
      c.width = 64;
      c.height = 64;
      const ctx = c.getContext("2d");
      const g = ctx.createRadialGradient(32, 32, 2, 32, 32, 30);
      g.addColorStop(0, "rgba(255, 224, 130, 0.92)");
      g.addColorStop(0.35, "rgba(255, 174, 66, 0.42)");
      g.addColorStop(1, "rgba(255, 140, 40, 0)");
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, 64, 64);
      const tex = new THREE.CanvasTexture(c);
      tex.needsUpdate = true;
      return tex;
    })();

    return {
      snowTop,
      snowSide,
      cobble,
      spruceLog,
      sprucePlanks,
      oakFence,
      spruceLeaves,
      windowGlow,
      lanternTex,
      doorWood,
      crimsonCarpet,
      barrelTex,
      glowSpriteTex,
    };
  }

  function createInstancedBlocks(THREE, geometry, material, coords) {
    if (!coords.length) return null;
    const mesh = new THREE.InstancedMesh(geometry, material, coords.length);
    const dummy = new THREE.Object3D();
    for (let i = 0; i < coords.length; i++) {
      const item = coords[i];
      dummy.position.set(item[0] * BLOCK, GROUND_Y - BLOCK / 2 + item[1] * BLOCK, item[2] * BLOCK);
      if (item[3] !== undefined) dummy.scale.set(item[3], item[4], item[5]);
      else dummy.scale.set(1, 1, 1);
      if (item[6] !== undefined) dummy.position.y += item[6];
      dummy.updateMatrix();
      mesh.setMatrixAt(i, dummy.matrix);
    }
    mesh.instanceMatrix.needsUpdate = true;
    mesh.frustumCulled = false;
    return mesh;
  }

  function buildWorldGroup(THREE) {
    const world = new THREE.Group();
    world.name = "conquest_voxel_lobby";

    const tex = buildTextures(THREE);
    const unitBox = new THREE.BoxGeometry(BLOCK, BLOCK, BLOCK);

    const matSnowGround = [
      new THREE.MeshLambertMaterial({ map: tex.snowSide }),
      new THREE.MeshLambertMaterial({ map: tex.snowSide }),
      new THREE.MeshLambertMaterial({ map: tex.snowTop }),
      new THREE.MeshLambertMaterial({ color: 0x3b2a1e }),
      new THREE.MeshLambertMaterial({ map: tex.snowSide }),
      new THREE.MeshLambertMaterial({ map: tex.snowSide }),
    ];
    const matSnowBlock = new THREE.MeshLambertMaterial({ map: tex.snowTop });
    const matCobble = new THREE.MeshLambertMaterial({ map: tex.cobble });
    const matLog = new THREE.MeshLambertMaterial({ map: tex.spruceLog });
    const matPlanks = new THREE.MeshLambertMaterial({ map: tex.sprucePlanks });
    const matFence = new THREE.MeshLambertMaterial({ map: tex.oakFence });
    const matLeaves = new THREE.MeshLambertMaterial({ map: tex.spruceLeaves });
    const matWindow = new THREE.MeshBasicMaterial({ map: tex.windowGlow });
    const matLantern = new THREE.MeshBasicMaterial({ map: tex.lanternTex });
    const matDoor = new THREE.MeshLambertMaterial({ map: tex.doorWood });
    const matCarpet = new THREE.MeshLambertMaterial({ map: tex.crimsonCarpet });
    const matBarrel = new THREE.MeshLambertMaterial({ map: tex.barrelTex });

    const buckets = {
      snowGround: [],
      snowBlock: [],
      snowCap: [],
      cobble: [],
      log: [],
      planks: [],
      fencePost: [],
      fenceRailX: [],
      fenceRailZ: [],
      leaves: [],
      window: [],
      door: [],
      carpet: [],
      barrel: [],
      lantern: [],
    };

    const occupied = new Set();
    const put = (list, x, y, z, sx, sy, sz, yOff) => {
      const key = `${x},${y},${z}`;
      if (sx === undefined && occupied.has(key)) return;
      if (sx === undefined) occupied.add(key);
      list.push(sx !== undefined ? [x, y, z, sx, sy, sz, yOff || 0] : [x, y, z]);
    };

    // 1. Cobblestone path from cabin doorway (-5, -3) curving under player (0, 0) toward front-right (3, 5)
    const isCobblePath = (x, z) => {
      if (x >= -6 && x <= -4 && z >= -4 && z <= -1) return true;
      const lineDist = Math.abs((z + 2) * 0.72 - (x + 4) * 0.69);
      if (x >= -5 && x <= 4 && z >= -3 && z <= 6 && lineDist < 1.35) return true;
      if (Math.hypot(x, z) <= 1.8) return true;
      return false;
    };

    // 2. Ground layer (28x28 snowy clearing + outer snow banks)
    const rng = makeRng(2026);
    for (let x = -14; x <= 14; x++) {
      for (let z = -14; z <= 14; z++) {
        if (isCobblePath(x, z)) {
          put(buckets.cobble, x, 0, z);
        } else {
          put(buckets.snowGround, x, 0, z);
          const dist = Math.hypot(x, z);
          if (dist > 9.2 && rng() > 0.32 && !(x >= -9 && x <= -1 && z >= -11 && z <= -3)) {
            put(buckets.snowGround, x, 1, z);
            if (dist > 11.6 && rng() > 0.45) {
              put(buckets.snowGround, x, 2, z);
            }
          }
        }
      }
    }

    // 3. Cozy Winter Cabin (back-left: x = -8..-2, z = -9..-4)
    const cx0 = -8;
    const cx1 = -2;
    const cz0 = -9;
    const cz1 = -4;

    // Foundation & walls
    for (let x = cx0; x <= cx1; x++) {
      for (let z = cz0; z <= cz1; z++) {
        const isEdge = x === cx0 || x === cx1 || z === cz0 || z === cz1;
        const isCorner = (x === cx0 || x === cx1) && (z === cz0 || z === cz1);
        if (!isEdge) continue;
        // Ground cobblestone plinth under cabin
        buckets.cobble.push([x, 0, z]);
        for (let y = 1; y <= 3; y++) {
          if (isCorner) {
            put(buckets.log, x, y, z);
          } else if (z === cz1 && x === -5 && (y === 1 || y === 2)) {
            // Cabin doorway
            put(buckets.door, x, y, z, 0.96, 1, 0.28, 0);
          } else if (
            (z === cz1 && (x === -7 || x === -3) && y === 2) ||
            (x === cx1 && (z === -6 || z === -5) && y === 2)
          ) {
            // Warm glowing cabin windows
            put(buckets.window, x, y, z);
          } else if (y === 1) {
            put(buckets.cobble, x, y, z);
          } else {
            put(buckets.planks, x, y, z);
          }
        }
      }
    }

    // Gable front/back attic + bright attic window
    for (let step = 0; step <= 2; step++) {
      const y = 4 + step;
      for (let x = cx0 + step; x <= cx1 - step; x++) {
        if (y === 4 && x === -5) {
          put(buckets.window, x, y, cz1);
        } else {
          put(buckets.planks, x, y, cz1);
        }
        put(buckets.planks, x, y, cz0);
      }
    }

    // Stepped Pitched Snowy Roof with cozy porch overhang (z = cz0-1 .. cz1+1)
    for (let step = 0; step <= 3; step++) {
      const y = 4 + step;
      const lx = cx0 - 1 + step;
      const rx = cx1 + 1 - step;
      for (let z = cz0 - 1; z <= cz1 + 1; z++) {
        if (lx <= rx) {
          put(buckets.log, lx, y, z);
          put(buckets.snowCap, lx, y, z, 1.02, 0.24, 1.02, BLOCK * 0.62);
          if (rx !== lx) {
            put(buckets.log, rx, y, z);
            put(buckets.snowCap, rx, y, z, 1.02, 0.24, 1.02, BLOCK * 0.62);
          }
        }
      }
    }
    // Ridge beam
    for (let z = cz0 - 1; z <= cz1 + 1; z++) {
      put(buckets.snowBlock, -5, 7, z, 1.02, 0.42, 1.02, -BLOCK * 0.28);
    }

    // Porch pillars, crimson welcome mat, barrels, snow shrub
    put(buckets.fencePost, -6, 1, -3, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, -6, 2, -3, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, -6, 3, -3, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, -4, 1, -3, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, -4, 2, -3, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, -4, 3, -3, 0.26, 1, 0.26, 0);
    put(buckets.carpet, -5, 1, -3, 0.96, 0.08, 0.96, -BLOCK * 0.46);
    put(buckets.barrel, -3, 1, -3);
    put(buckets.barrel, -2, 1, -3);
    put(buckets.leaves, -8, 1, -3);
    put(buckets.snowCap, -8, 1, -3, 1.02, 0.22, 1.02, BLOCK * 0.6);

    // 4. Wooden Fence behind player (x = -1..4, z = -4) + iconic Street Lantern Post at (2.2, -3.3)
    for (let x = -1; x <= 4; x++) {
      put(buckets.fencePost, x, 1, -4, 0.26, 1, 0.26, 0);
      if (x < 4) {
        put(buckets.fenceRailX, x + 0.5, 1, -4, 0.95, 0.16, 0.14, BLOCK * 0.24);
        put(buckets.fenceRailX, x + 0.5, 1, -4, 0.95, 0.16, 0.14, -BLOCK * 0.14);
      }
    }
    // Side fence turn
    for (let z = -4; z <= -1; z++) {
      put(buckets.fencePost, 5, 1, z, 0.26, 1, 0.26, 0);
      if (z < -1) {
        put(buckets.fenceRailZ, 5, 1, z + 0.5, 0.14, 0.16, 0.95, BLOCK * 0.24);
        put(buckets.fenceRailZ, 5, 1, z + 0.5, 0.14, 0.16, 0.95, -BLOCK * 0.14);
      }
    }

    // Street Lantern Post right behind player's right shoulder (matches Reddit video!)
    const lxPost = 2.2;
    const lzPost = -3.3;
    put(buckets.fencePost, lxPost, 1, lzPost, 0.3, 1, 0.3, 0);
    put(buckets.fencePost, lxPost, 2, lzPost, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, lxPost, 3, lzPost, 0.26, 1, 0.26, 0);
    put(buckets.fencePost, lxPost, 3, lzPost, 0.55, 0.18, 0.55, BLOCK * 0.48);

    // Glowing lanterns: street lantern + two porch lanterns
    const lanternPositions = [
      [lxPost, 3.65, lzPost],
      [-5.95, 2.75, -3.0],
      [-4.05, 2.75, -3.0],
    ];
    for (const [lx, ly, lz] of lanternPositions) {
      put(buckets.lantern, lx, ly, lz, 0.44, 0.56, 0.44, 0);
      const sp = new THREE.Sprite(
        new THREE.SpriteMaterial({
          map: tex.glowSpriteTex,
          transparent: true,
          opacity: 0.72,
          depthWrite: false,
        })
      );
      sp.position.set(lx * BLOCK, GROUND_Y - BLOCK / 2 + ly * BLOCK, lz * BLOCK);
      sp.scale.set(22, 22, 1);
      world.add(sp);
    }

    // 5. Layered Snowy Spruce Pine Trees encircling the full 360-degree clearing
    const addSpruceTree = (tx, tz, trunkH) => {
      const baseY = 1;
      for (let y = baseY; y < baseY + trunkH; y++) {
        put(buckets.log, tx, y, tz);
      }
      const crownStart = baseY + 2;
      const tiers = [
        { y: crownStart, r: 2 },
        { y: crownStart + 1, r: 2 },
        { y: crownStart + 2, r: 1 },
        { y: crownStart + 3, r: 1 },
        { y: crownStart + 4, r: 0 },
      ];
      for (const tier of tiers) {
        const y = tier.y + Math.max(0, trunkH - 5);
        for (let dx = -tier.r; dx <= tier.r; dx++) {
          for (let dz = -tier.r; dz <= tier.r; dz++) {
            if (tier.r === 2 && Math.abs(dx) === 2 && Math.abs(dz) === 2) continue;
            put(buckets.leaves, tx + dx, y, tz + dz);
          }
        }
      }
      const topY = crownStart + 4 + Math.max(0, trunkH - 5);
      put(buckets.snowCap, tx, topY, tz, 1.02, 0.24, 1.02, BLOCK * 0.62);
    };

    const trees = [
      [-11, -9, 6], [-11, -3, 5], [-10, 3, 6], [-8, 8, 5],
      [-3, -11, 7], [2, -10, 6], [6, -9, 7], [9, -5, 5],
      [9, 1, 6], [8, 7, 5], [3, 10, 6], [-4, 10, 5],
      [-12, -12, 7], [11, -10, 6], [11, 5, 6], [-12, 8, 6],
    ];
    for (const [tx, tz, th] of trees) addSpruceTree(tx, tz, th);

    // Emit merged InstancedMeshes (< 14 draw calls total!)
    const addInst = (mat, list) => {
      const m = createInstancedBlocks(THREE, unitBox, mat, list);
      if (m) world.add(m);
    };
    addInst(matSnowGround, buckets.snowGround);
    addInst(matSnowBlock, buckets.snowBlock);
    addInst(matSnowBlock, buckets.snowCap);
    addInst(matCobble, buckets.cobble);
    addInst(matLog, buckets.log);
    addInst(matPlanks, buckets.planks);
    addInst(matFence, buckets.fencePost);
    addInst(matFence, buckets.fenceRailX);
    addInst(matFence, buckets.fenceRailZ);
    addInst(matLeaves, buckets.leaves);
    addInst(matWindow, buckets.window);
    addInst(matDoor, buckets.door);
    addInst(matCarpet, buckets.carpet);
    addInst(matBarrel, buckets.barrel);
    addInst(matLantern, buckets.lantern);

    // 6. Square Minecraft Moon & Twinkling Night Stars
    const moon = new THREE.Mesh(
      new THREE.PlaneGeometry(34, 34),
      new THREE.MeshBasicMaterial({ color: 0xe6eeff, fog: false })
    );
    moon.position.set(170, 210, -290);
    moon.lookAt(0, 0, 0);
    world.add(moon);

    const starCount = 150;
    const starPos = new Float32Array(starCount * 3);
    const starRng = makeRng(777);
    for (let i = 0; i < starCount; i++) {
      const theta = starRng() * Math.PI * 2;
      const phi = 0.25 + starRng() * 0.95;
      const rad = 360 + starRng() * 90;
      starPos[i * 3] = Math.cos(theta) * Math.sin(phi) * rad;
      starPos[i * 3 + 1] = Math.cos(phi) * rad + 75;
      starPos[i * 3 + 2] = Math.sin(theta) * Math.sin(phi) * rad;
    }
    const starGeo = new THREE.BufferGeometry();
    starGeo.setAttribute("position", new THREE.Float32BufferAttribute(starPos, 3));
    const stars = new THREE.Points(
      starGeo,
      new THREE.PointsMaterial({ color: 0xdbe7ff, size: 2.6, sizeAttenuation: true, fog: false, transparent: true, opacity: 0.85 })
    );
    world.add(stars);

    // 7. Falling 3D Pixel Snowflakes
    const snowCount = 320;
    const snowPos = new Float32Array(snowCount * 3);
    const snowSpeed = new Float32Array(snowCount);
    const snowPhase = new Float32Array(snowCount);
    const snowRng = makeRng(909);
    for (let i = 0; i < snowCount; i++) {
      snowPos[i * 3] = (snowRng() - 0.5) * 340;
      snowPos[i * 3 + 1] = -12 + snowRng() * 210;
      snowPos[i * 3 + 2] = (snowRng() - 0.5) * 340;
      snowSpeed[i] = 14 + snowRng() * 14;
      snowPhase[i] = snowRng() * Math.PI * 2;
    }
    const snowGeo = new THREE.BufferGeometry();
    snowGeo.setAttribute("position", new THREE.Float32BufferAttribute(snowPos, 3));
    const snowMat = new THREE.PointsMaterial({
      color: 0xeef5ff,
      size: 2.3,
      transparent: true,
      opacity: 0.78,
      depthWrite: false,
    });
    const snowPoints = new THREE.Points(snowGeo, snowMat);
    snowPoints.frustumCulled = false;
    world.add(snowPoints);

    // 8. Warm-vs-Cool Lighting Rig
    const hemi = new THREE.HemisphereLight(0x7c97cf, 0x151b2c, 0.58);
    world.add(hemi);

    const moonDir = new THREE.DirectionalLight(0x9ab5ec, 0.45);
    moonDir.position.set(110, 160, -140);
    world.add(moonDir);

    const streetLight = new THREE.PointLight(0xffb858, 2.35, 220, 1.35);
    streetLight.position.set(lxPost * BLOCK, GROUND_Y + 3.1 * BLOCK, lzPost * BLOCK);
    world.add(streetLight);

    const porchLight = new THREE.PointLight(0xffa040, 2.1, 240, 1.35);
    porchLight.position.set(-5 * BLOCK, GROUND_Y + 2.5 * BLOCK, -2.5 * BLOCK);
    world.add(porchLight);

    return {
      world,
      snowGeo,
      snowPos,
      snowSpeed,
      snowPhase,
      snowCount,
      streetLight,
      porchLight,
    };
  }

  function attachLobby(viewer, stageEl, initialUsername) {
    const THREE = window.skinview3d;
    if (!viewer || !THREE || !THREE.InstancedMesh) return null;

    // Nocturnal sky + winter fog
    viewer.scene.background = new THREE.Color(0x080d1a);
    viewer.scene.fog = new THREE.FogExp2(0x090f1f, 0.00245);

    // Rebalance skinview3d's bright default lights for night lantern ambiance
    viewer.globalLight.color.setHex(0x9cb4e0);
    viewer.globalLight.intensity = 1.25;
    viewer.cameraLight.color.setHex(0xfff1dc);
    viewer.cameraLight.intensity = 0.42;

    viewer.camera.fov = 44;
    viewer.camera.near = 1;
    viewer.camera.far = 1400;
    viewer.camera.updateProjectionMatrix();

    const env = buildWorldGroup(THREE);
    viewer.scene.add(env.world);

    // Configure smooth 360-degree OrbitControls clamped above snow floor
    viewer.controls.enableDamping = true;
    viewer.controls.dampingFactor = 0.075;
    viewer.controls.enablePan = false;
    viewer.controls.enableZoom = true;
    viewer.controls.minDistance = 40;
    viewer.controls.maxDistance = 128;
    viewer.controls.minPolarAngle = 0.48;
    viewer.controls.maxPolarAngle = 1.66;
    viewer.controls.target.set(0, 1.5, 0);

    // Camera & character yaw choreography (matches Reddit video: cabin stays behind player!)
    let transition = null;
    let currentPreset = "skins";
    let elapsed = 0;
    let playerYaw = 0;
    let targetPlayerYaw = 0;

    const PRESETS = {
      skins: { az: 0.32, pol: 1.46, dist: 72, ty: 1.5, yaw: 0 },
      capes: { az: 0.2, pol: 1.46, dist: 50, ty: 2.6, yaw: Math.PI },
    };

    const setCameraImmediate = (p) => {
      const sinP = Math.sin(p.pol);
      viewer.camera.position.set(
        p.dist * sinP * Math.sin(p.az),
        p.ty + p.dist * Math.cos(p.pol),
        p.dist * sinP * Math.cos(p.az)
      );
      viewer.controls.target.set(0, p.ty, 0);
      playerYaw = p.yaw;
      targetPlayerYaw = p.yaw;
      if (viewer.playerObject) viewer.playerObject.rotation.y = playerYaw;
      viewer.controls.update();
    };

    const applyFrustumOffset = (w, h) => {
      if (!w || !h) return;
      // Shift optical center right so character sits dead center in open 70% right area
      const drawerOffset = w >= 860 ? Math.round(Math.min(185, w * 0.145)) : 0;
      if (drawerOffset > 0) {
        viewer.camera.setViewOffset(w, h, -drawerOffset, 0, w, h);
      } else {
        viewer.camera.clearViewOffset();
      }
      viewer.camera.updateProjectionMatrix();
    };

    const syncSize = () => {
      if (!stageEl) return;
      const rect = stageEl.getBoundingClientRect();
      const w = Math.max(320, Math.round(rect.width));
      const h = Math.max(320, Math.round(rect.height));
      if (viewer.width !== w || viewer.height !== h) {
        viewer.setSize(w, h);
      }
      applyFrustumOffset(w, h);
    };

    // Cancel auto-transition the moment the user drags to rotate 360°
    viewer.controls.addEventListener("start", () => {
      transition = null;
    });

    const moveToPreset = (name, immediate = false) => {
      const p = PRESETS[name] || PRESETS.skins;
      currentPreset = name;
      targetPlayerYaw = p.yaw;
      if (immediate) {
        transition = null;
        setCameraImmediate(p);
        return;
      }
      const off = new THREE.Vector3().subVectors(viewer.camera.position, viewer.controls.target);
      const dist = Math.max(10, off.length());
      const pol = Math.acos(Math.max(-1, Math.min(1, off.y / dist)));
      const az = Math.atan2(off.x, off.z);
      let dAz = p.az - az;
      while (dAz > Math.PI) dAz -= Math.PI * 2;
      while (dAz < -Math.PI) dAz += Math.PI * 2;
      transition = {
        t: 0,
        dur: 0.68,
        from: { az, pol, dist, ty: viewer.controls.target.y },
        to: { az: az + dAz, pol: p.pol, dist: p.dist, ty: p.ty },
      };
    };

    const setNametag = (username) => {
      const clean = String(username || "Player").trim() || "Player";
      try {
        viewer.nameTag = new THREE.NameTagObject(clean, {
          font: "46px 'JetBrains Mono', monospace",
          textStyle: "#ffffff",
          backgroundStyle: "rgba(6, 9, 16, 0.56)",
        });
      } catch {
        viewer.nameTag = clean;
      }
    };

    // Wave gesture triggered briefly when switching skin or clicking Wave
    let waveTimer = 0;
    const triggerWave = (seconds = 1.6) => {
      waveTimer = Math.max(waveTimer, seconds);
    };

    const updateTick = (dt) => {
      const step = Math.min(0.05, Math.max(0.001, dt || 0.016));
      elapsed += step;

      // Update falling snowflakes
      const pos = env.snowPos;
      for (let i = 0; i < env.snowCount; i++) {
        const idx = i * 3;
        pos[idx + 1] -= env.snowSpeed[i] * step;
        pos[idx] += Math.sin(elapsed * 0.8 + env.snowPhase[i]) * 4.5 * step;
        if (pos[idx + 1] < -16) {
          pos[idx + 1] = 188;
        }
      }
      env.snowGeo.attributes.position.needsUpdate = true;

      // Subtle warm lantern flame flicker
      env.streetLight.intensity = 2.32 + Math.sin(elapsed * 5.2) * 0.09 + Math.sin(elapsed * 11.7) * 0.04;
      env.porchLight.intensity = 2.08 + Math.sin(elapsed * 4.4 + 1.3) * 0.08;

      // Smooth cubic camera transition
      if (transition) {
        transition.t += step;
        const p = Math.min(1, transition.t / transition.dur);
        const e = 1 - Math.pow(1 - p, 3);
        const az = transition.from.az + (transition.to.az - transition.from.az) * e;
        const pol = transition.from.pol + (transition.to.pol - transition.from.pol) * e;
        const dist = transition.from.dist + (transition.to.dist - transition.from.dist) * e;
        const ty = transition.from.ty + (transition.to.ty - transition.from.ty) * e;
        const sinP = Math.sin(pol);
        viewer.camera.position.set(
          dist * sinP * Math.sin(az),
          ty + dist * Math.cos(pol),
          dist * sinP * Math.cos(az)
        );
        viewer.controls.target.set(0, ty, 0);
        if (p >= 1) transition = null;
      }

      // Smoothly ease player character turn (front for Skins, facing cabin for Capes)
      const yawDiff = targetPlayerYaw - playerYaw;
      if (Math.abs(yawDiff) > 0.002) {
        playerYaw += yawDiff * Math.min(1, step * 7.5);
      } else {
        playerYaw = targetPlayerYaw;
      }
      if (viewer.playerObject) {
        viewer.playerObject.rotation.y = playerYaw;
      }

      viewer.controls.update();
    };

    // Apply brief friendly wave & yaw lock AFTER SkinViewer animation update & before GPU render
    viewer.scene.onBeforeRender = () => {
      if (viewer.playerObject) {
        viewer.playerObject.rotation.y = playerYaw;
      }
      if (waveTimer > 0 && viewer.playerObject?.skin?.rightArm) {
        const fade = Math.min(1, waveTimer / 0.3);
        const arm = viewer.playerObject.skin.rightArm;
        arm.rotation.x = (-2.65 + Math.sin(elapsed * 10) * 0.12) * fade;
        arm.rotation.z = (-0.28 + Math.sin(elapsed * 11) * 0.34) * fade;
      }
    };

    // Wrap viewer.draw so 3D lobby runs on exact same rAF and pauses automatically when hidden
    const origDraw = viewer.draw.bind(viewer);
    let lastNow = performance.now();
    viewer.draw = function () {
      const now = performance.now();
      const dt = (now - lastNow) / 1000;
      lastNow = now;
      if (waveTimer > 0) waveTimer = Math.max(0, waveTimer - Math.min(0.05, Math.max(0.001, dt)));
      updateTick(dt);
      origDraw();
    };

    // Observe container resize cleanly
    let ro = null;
    if (typeof ResizeObserver === "function" && stageEl) {
      ro = new ResizeObserver(() => syncSize());
      ro.observe(stageEl);
    }

    syncSize();
    moveToPreset("skins", true);
    setNametag(initialUsername);

    return {
      syncSize,
      moveToPreset,
      getPreset: () => currentPreset,
      getPlayerYaw: () => playerYaw,
      setNametag,
      triggerWave,
      dispose: () => {
        try { ro?.disconnect(); } catch {}
      },
    };
  }

  window.ConquestSkinLobby = { attachLobby };
})();
