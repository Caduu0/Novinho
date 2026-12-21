//! Visão geral do admin: blocos que a pessoa arrasta e redimensiona. Fica salvo só neste PC.
//! A tela tem 12 colunas; os blocos entram em fila e a linha que sobra espaço estica até a borda.
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::*;

/// (qual número, largura em colunas, altura em unidades)
pub type Block = (u8, u8, u8);

const COLS: u32 = 12;
const MIN_SPAN: i32 = 3;
/// Altura máxima de um bloco, em passos da grade (cada nível de finura multiplica por 4).
const BASE_ROWS: i32 = 4;

/// 0 Membros, 2 Mensagens, 3 Em call agora, 4 Convites ativos, lado a lado (como na imagem aprovada).
/// 1 Canais saiu do padrão, mas um painel salvo que o tenha continua valendo.
const DEFAULT: [Block; 4] = [(0, 3, 2), (2, 3, 2), (3, 3, 2), (4, 3, 2)];
/// O padrão antigo (dois grandes em cima, três embaixo): quem nunca mexeu passa para o novo.
const OLD_DEFAULT: [Block; 5] = [(0, 6, 2), (1, 6, 2), (2, 4, 2), (3, 4, 2), (4, 4, 2)];

/// O padrão na finura `g`: as alturas são contadas em passos menores, o desenho é o mesmo.
fn default_for(g: u8) -> Vec<Block> {
    DEFAULT.iter().map(|b| (b.0, b.1, b.2 * g)).collect()
}

fn grid_of(saved: u8) -> u8 {
    saved.clamp(1, 3)
}

/// O que veio do disco só vale se tiver cada bloco uma vez, com tamanho possível (na finura `g`).
fn clean(saved: &[Block], g: u8) -> Vec<Block> {
    let mut kinds: Vec<u8> = saved.iter().map(|b| b.0).collect();
    kinds.sort_unstable();
    let old = saved.len() == 5 && saved.iter().zip(OLD_DEFAULT.iter()).all(|(a, b)| a.0 == b.0 && a.1 == b.1 && a.2 == b.2 * g);
    let ok = !old
        && (kinds == [0, 1, 2, 3, 4] || kinds == [0, 2, 3, 4])
        && saved.iter().all(|b| (MIN_SPAN..=COLS as i32).contains(&(b.1 as i32)) && (1..=BASE_ROWS * g as i32).contains(&(b.2 as i32)));
    if ok { saved.to_vec() } else { default_for(g) }
}

/// Posição de cada bloco como fração da área (x, y, largura, altura) e a altura total em unidades.
fn place(blocks: &[Block]) -> (Vec<[f32; 4]>, u32) {
    let mut rows: Vec<Vec<Block>> = Vec::new();
    let mut used = 0;
    for &b in blocks {
        if rows.is_empty() || used + b.1 as u32 > COLS {
            rows.push(Vec::new());
            used = 0;
        }
        used += b.1 as u32;
        rows.last_mut().unwrap().push(b);
    }
    let tall = |r: &Vec<Block>| r.iter().map(|b| b.2 as u32).max().unwrap_or(1);
    let total: u32 = rows.iter().map(tall).sum();
    let mut out = Vec::with_capacity(blocks.len());
    let mut y = 0;
    for row in &rows {
        let width: u32 = row.iter().map(|b| b.1 as u32).sum();
        let mut x = 0;
        for b in row {
            out.push([x as f32 / width as f32, y as f32 / total as f32, b.1 as f32 / width as f32, tall(row) as f32 / total as f32]);
            x += b.1 as u32;
        }
        y += tall(row);
    }
    (out, total)
}

/// Qual bloco está debaixo do ponto (frações da área); -1 se nenhum.
fn at(places: &[[f32; 4]], x: f32, y: f32) -> i32 {
    places
        .iter()
        .position(|p| x >= p[0] && x < p[0] + p[2] && y >= p[1] && y < p[1] + p[3])
        .map_or(-1, |i| i as i32)
}

/// Troca dois blocos de lugar. O tamanho é do lugar: o desenho da tela não muda.
fn swap(blocks: &mut [Block], a: usize, b: usize) {
    if a < blocks.len() && b < blocks.len() {
        let (ka, kb) = (blocks[a].0, blocks[b].0);
        blocks[a].0 = kb;
        blocks[b].0 = ka;
    }
}

fn resize(blocks: &mut [Block], i: usize, span: i32, rows: i32, g: u8) {
    if let Some(b) = blocks.get_mut(i) {
        b.1 = span.clamp(MIN_SPAN, COLS as i32) as u8;
        b.2 = rows.clamp(1, BASE_ROWS * g as i32) as u8;
    }
}

fn tiles(blocks: &[Block]) -> (Vec<OverviewTile>, i32) {
    let (places, total) = place(blocks);
    let list = blocks
        .iter()
        .zip(places)
        .map(|(b, p)| OverviewTile { kind: b.0 as i32, span: b.1 as i32, rows: b.2 as i32, x: p[0], y: p[1], w: p[2], h: p[3] })
        .collect();
    (list, total as i32)
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let grid = Rc::new(std::cell::Cell::new(grid_of(ctx.prefs.lock().unwrap().overview_grid)));
    let blocks = Rc::new(std::cell::RefCell::new(clean(&ctx.prefs.lock().unwrap().overview_blocks, grid.get())));
    let model = Rc::new(VecModel::<OverviewTile>::default());
    let admin = window.global::<Admin>();
    admin.set_tiles(ModelRc::from(model.clone()));
    admin.set_tiles_grid(grid.get() as i32);

    // atualiza linha por linha: recriar a lista soltaria o bloco que está sendo puxado
    let show = {
        let (blocks, model, weak) = (blocks.clone(), model.clone(), window.as_weak());
        Rc::new(move || {
            let (list, total) = tiles(&blocks.borrow());
            if model.row_count() == list.len() {
                for (i, t) in list.into_iter().enumerate() {
                    model.set_row_data(i, t);
                }
            } else {
                model.set_vec(list);
            }
            if let Some(w) = weak.upgrade() {
                w.global::<Admin>().set_tiles_height(total);
            }
        })
    };
    show();

    let save = {
        let (blocks, grid, c) = (blocks.clone(), grid.clone(), ctx.clone());
        Rc::new(move || {
            let mut p = c.prefs.lock().unwrap();
            p.overview_blocks = blocks.borrow().clone();
            p.overview_grid = grid.get();
            save_prefs(&p);
        })
    };

    let b = blocks.clone();
    admin.on_tile_at(move |x, y| at(&place(&b.borrow()).0, x, y));
    let (b, s, keep) = (blocks.clone(), show.clone(), save.clone());
    admin.on_tile_swap(move |from, to| {
        swap(&mut b.borrow_mut(), from as usize, to as usize);
        s();
        keep();
    });
    let (b, s, g) = (blocks.clone(), show.clone(), grid.clone());
    admin.on_tile_resize(move |i, span, rows| {
        resize(&mut b.borrow_mut(), i as usize, span, rows, g.get());
        s();
    });
    // grade mais fina = alturas contadas em passos menores; o desenho atual não muda
    let (b, s, g, keep, weak) = (blocks.clone(), show.clone(), grid.clone(), save.clone(), window.as_weak());
    admin.on_tiles_grid_step(move |d| {
        let (old, new) = (g.get(), grid_of((g.get() as i32 + d.signum()).clamp(1, 3) as u8));
        if new == old {
            return;
        }
        for blk in b.borrow_mut().iter_mut() {
            blk.2 = ((blk.2 as u32 * new as u32 / old as u32).max(1)).min((BASE_ROWS * new as i32) as u32) as u8;
        }
        g.set(new);
        if let Some(w) = weak.upgrade() {
            w.global::<Admin>().set_tiles_grid(new as i32);
        }
        s();
        keep();
    });
    let keep = save.clone();
    admin.on_tiles_save(move || keep());
    admin.on_tiles_reset(move || {
        *blocks.borrow_mut() = default_for(grid.get());
        show();
        save();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padrao_e_quatro_lado_a_lado() {
        let (p, total) = place(&DEFAULT);
        assert_eq!(total, 2);
        assert_eq!(p[0], [0.0, 0.0, 0.25, 1.0]);
        assert_eq!(p[3], [0.75, 0.0, 0.25, 1.0]);
    }

    #[test]
    fn padrao_antigo_vira_o_novo() {
        assert_eq!(clean(&OLD_DEFAULT, 1), default_for(1));
    }

    #[test]
    fn um_grande_em_cima_e_quatro_pequenos_embaixo() {
        let (p, total) = place(&[(2, 12, 3), (0, 3, 1), (1, 3, 1), (3, 3, 1), (4, 3, 1)]);
        assert_eq!(total, 4);
        assert_eq!(p[0], [0.0, 0.0, 1.0, 0.75]);
        assert_eq!(p[1], [0.0, 0.75, 0.25, 0.25]);
        assert_eq!(p[4], [0.75, 0.75, 0.25, 0.25]);
    }

    #[test]
    fn linha_com_sobra_estica_ate_a_borda() {
        let (p, _) = place(&[(0, 3, 1), (1, 12, 1)]);
        assert_eq!(p[0][2], 1.0);
    }

    #[test]
    fn acha_o_bloco_debaixo_do_mouse() {
        let p = place(&DEFAULT).0;
        assert_eq!(at(&p, 0.3, 0.2), 1);
        assert_eq!(at(&p, 0.9, 0.9), 3);
        assert_eq!(at(&p, 1.5, 0.2), -1);
    }

    #[test]
    fn trocar_leva_o_numero_e_deixa_o_desenho() {
        let mut b = DEFAULT.to_vec();
        let b0 = b[0];
        let b3 = b[3];
        swap(&mut b, 0, 3);
        assert_eq!(b[0], (b3.0, b0.1, b0.2));
        assert_eq!(b[3], (b0.0, b3.1, b3.2));
        swap(&mut b, 0, 9);
        assert_eq!(b[0], (b3.0, b0.1, b0.2));
    }

    #[test]
    fn tamanho_tem_limite() {
        let mut b = DEFAULT.to_vec();
        resize(&mut b, 0, 40, 0, 1);
        assert_eq!(b[0], (0, 12, 1));
        resize(&mut b, 0, 1, 9, 1);
        assert_eq!(b[0], (0, 3, 4));
        resize(&mut b, 0, 1, 20, 3);
        assert_eq!(b[0], (0, 3, 12));
    }

    #[test]
    fn arquivo_estragado_volta_ao_padrao() {
        assert_eq!(clean(&[], 1), DEFAULT.to_vec());
        assert_eq!(clean(&[(0, 6, 2); 5], 1), DEFAULT.to_vec());
        // linha mais alta que a grade permite também volta ao padrão
        assert_eq!(clean(&[(0, 6, 8), (1, 6, 2), (2, 4, 2), (3, 4, 2), (4, 4, 2)], 1), DEFAULT.to_vec());
        let ok = vec![(4, 12, 3), (3, 3, 1), (2, 3, 1), (1, 3, 1), (0, 3, 1)];
        assert_eq!(clean(&ok, 1), ok);
    }

    #[test]
    fn grade_fina_mantem_o_desenho() {
        let (a, _) = place(&DEFAULT);
        let (b, total) = place(&default_for(3));
        assert_eq!(total, 6);
        assert_eq!(a, b);
    }
}
