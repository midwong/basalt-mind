//! 应用图标程序化生成（build.rs 与主程序共用，纯 std 无依赖）。
//! 设计：深色圆角瓦片 + 三条渐亮橙色竖条（呼应 Basalt 主题色 #FF7A3D）。

/// 点 (px, py) 到圆角矩形（中心 cx/cy，半宽 hw、半高 hh，圆角 r）的符号距离。
fn sd_round_rect(px: f64, py: f64, cx: f64, cy: f64, hw: f64, hh: f64, r: f64) -> f64 {
    let dx = (px - cx).abs() - (hw - r);
    let dy = (py - cy).abs() - (hh - r);
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    ox.hypot(oy) + dx.max(dy).min(0.0) - r
}

/// 覆盖率（0..1），边缘约 1 个大像素宽的抗锯齿。
fn cover(sd: f64) -> f64 {
    (0.5 - sd).clamp(0.0, 1.0)
}

/// 渲染 size×size 图标，返回自上而下的 BGRA（直Alpha，每像素 4 字节）。
pub fn render(size: u32) -> Vec<u8> {
    const SS: u32 = 4; // 超采样倍数
    let big = size * SS;
    let b = big as f64;

    // 瓦片：5.5% 边距、20.5% 圆角，深色 #1B1B24
    let tile_c = b / 2.0;
    let tile_hw = b * 0.445;
    let tile_r = b * 0.205;
    let tile_col = (27.0, 27.0, 36.0);

    // 三条上升竖条：宽 13.5%、间距 8.5%、基线 75.5%，高度 24%/38%/52%
    let bw = b * 0.135;
    let gap = b * 0.085;
    let start_x = (b - (3.0 * bw + 2.0 * gap)) / 2.0;
    let base_y = b * 0.755;
    let bar_r = b * 0.045;
    let heights = [0.24_f64, 0.38, 0.52];
    let cols = [(217.0, 90.0, 40.0), (242.0, 102.0, 43.0), (255.0, 122.0, 61.0)];

    // 预乘颜色累积（4×4 盒式降采样，避免边缘黑边）
    let mut acc = vec![0.0f64; (big as usize) * (big as usize) * 4];
    for y in 0..big {
        for x in 0..big {
            let px = x as f64 + 0.5;
            let py = y as f64 + 0.5;
            let a_tile = cover(sd_round_rect(px, py, tile_c, tile_c, tile_hw, tile_hw, tile_r));
            if a_tile <= 0.0 {
                continue;
            }
            // 取覆盖最高的竖条（互不重叠）
            let mut ba = 0.0_f64;
            let mut bc = tile_col;
            for i in 0..3 {
                let h = b * heights[i];
                let cx = start_x + bw / 2.0 + i as f64 * (bw + gap);
                let sd = sd_round_rect(px, py, cx, base_y - h / 2.0, bw / 2.0, h / 2.0, bar_r);
                let a = cover(sd);
                if a > ba {
                    ba = a;
                    bc = cols[i];
                }
            }
            // 竖条色叠在瓦片色上
            let r = bc.0 * ba + tile_col.0 * (1.0 - ba);
            let g = bc.1 * ba + tile_col.1 * (1.0 - ba);
            let bl = bc.2 * ba + tile_col.2 * (1.0 - ba);
            let idx = ((y as usize) * (big as usize) + (x as usize)) * 4;
            acc[idx] = r / 255.0 * a_tile;
            acc[idx + 1] = g / 255.0 * a_tile;
            acc[idx + 2] = bl / 255.0 * a_tile;
            acc[idx + 3] = a_tile;
        }
    }

    // 降采样 + 解预乘 → 自上而下 BGRA
    let mut out = vec![0u8; (size as usize) * (size as usize) * 4];
    let n = (SS * SS) as f64;
    for oy in 0..size {
        for ox in 0..size {
            let mut pr = 0.0;
            let mut pg = 0.0;
            let mut pb = 0.0;
            let mut pa = 0.0;
            for dy in 0..SS {
                for dx in 0..SS {
                    let idx = (((oy * SS + dy) * big + (ox * SS + dx)) as usize) * 4;
                    pr += acc[idx];
                    pg += acc[idx + 1];
                    pb += acc[idx + 2];
                    pa += acc[idx + 3];
                }
            }
            pr /= n;
            pg /= n;
            pb /= n;
            pa /= n;
            let oidx = ((oy as usize) * (size as usize) + (ox as usize)) * 4;
            if pa > 1e-6 {
                out[oidx] = ((pb / pa * 255.0) + 0.5).min(255.0) as u8; // B
                out[oidx + 1] = ((pg / pa * 255.0) + 0.5).min(255.0) as u8; // G
                out[oidx + 2] = ((pr / pa * 255.0) + 0.5).min(255.0) as u8; // R
            }
            out[oidx + 3] = (pa * 255.0 + 0.5).min(255.0) as u8; // A
        }
    }
    out
}

/// 编码多尺寸 ICO 文件（16/24/32/48/64/128/256，32bpp BMP 条目）。
pub fn build_ico() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let n = sizes.len();
    let mut images: Vec<Vec<u8>> = Vec::with_capacity(n);
    let mut offsets: Vec<u32> = Vec::with_capacity(n);
    let mut offset = 6u32 + 16 * n as u32;
    for &s in &sizes {
        let rgba = render(s); // 自上而下 BGRA
        let xor_len = (s * s * 4) as usize;
        let and_len = (((s + 31) / 32) * 4 * s) as usize;
        let mut img: Vec<u8> = Vec::with_capacity(40 + xor_len + and_len);
        img.extend_from_slice(&40u32.to_le_bytes()); // biSize
        img.extend_from_slice(&(s as i32).to_le_bytes()); // biWidth
        img.extend_from_slice(&((s * 2) as i32).to_le_bytes()); // biHeight（XOR+AND 双倍高）
        img.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        img.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
        img.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
        img.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes()); // biSizeImage
        img.extend_from_slice(&[0u8; 16]); // 保留字段
        // XOR 位图（自下而上）
        let row = (s * 4) as usize;
        for chunk in rgba.chunks(row).rev() {
            img.extend_from_slice(chunk);
        }
        // AND 掩码全 0（32bpp 带 Alpha 时不使用）
        img.extend(std::iter::repeat(0u8).take(and_len));
        offsets.push(offset);
        offset += img.len() as u32;
        images.push(img);
    }

    let mut out: Vec<u8> = Vec::with_capacity(offset as usize);
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = icon
    out.extend_from_slice(&(n as u16).to_le_bytes()); // count
    for (i, &s) in sizes.iter().enumerate() {
        out.push(if s >= 256 { 0 } else { s as u8 }); // 宽（0 表示 256）
        out.push(if s >= 256 { 0 } else { s as u8 }); // 高
        out.extend_from_slice(&[0, 0]); // 调色板数、保留（各 1 字节，条目共 16 字节）
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bitCount
        out.extend_from_slice(&(images[i].len() as u32).to_le_bytes()); // bytesInRes
        out.extend_from_slice(&offsets[i].to_le_bytes()); // imageOffset
    }
    for img in images {
        out.extend_from_slice(&img);
    }
    out
}