//! Lógica de apresentação pura (sem UI): iniciais, cor de avatar, agrupamento de membros.

use novinho_proto::{MemberInfo, Role};

/// Primeira letra de cada um dos 2 primeiros nomes, em maiúsculas. Vazio → "?".
pub fn initials(display_name: &str) -> String {
    let s: String = display_name
        .split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(|c| c.to_uppercase())
        .collect();
    if s.is_empty() { "?".into() } else { s }
}

const PALETTE: [u32; 8] = [
    0x5865f2, 0x3ba55d, 0xeb459e, 0xfaa81a, 0xed4245, 0x1abc9c, 0x9b59b6, 0xe67e22,
];

/// Cor RGB determinística do avatar a partir do id do usuário.
pub fn avatar_color(user_id: i64) -> u32 {
    // Hash multiplicativo: os bits baixos de um snowflake quase não variam entre ids.
    let h = (user_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    PALETTE[(h >> 61) as usize] // 3 bits altos -> 0..8, igual ao tamanho da paleta
}

#[derive(Debug, Clone)]
pub struct MemberGroup {
    pub title: String,
    pub members: Vec<MemberInfo>,
}

/// DONO / ADMIN / MEMBROS (só os não vazios); em cada grupo online primeiro, depois A-Z sem caixa.
pub fn group_members(mut members: Vec<MemberInfo>) -> Vec<MemberGroup> {
    members.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.user.display_name.to_lowercase().cmp(&b.user.display_name.to_lowercase()))
    });
    // Como no Discord: só quem está online fica nos grupos por cargo; todos os offline vão juntos
    // para um grupo "OFFLINE" no fim.
    let mut groups: Vec<MemberGroup> = [(Role::Owner, "DONO"), (Role::Admin, "ADMIN"), (Role::Member, "MEMBROS")]
        .into_iter()
        .filter_map(|(role, title)| {
            let ms: Vec<MemberInfo> = members.iter().filter(|m| m.online && m.user.role == role).cloned().collect();
            (!ms.is_empty()).then(|| MemberGroup { title: title.into(), members: ms })
        })
        .collect();
    let off: Vec<MemberInfo> = members.iter().filter(|m| !m.online).cloned().collect();
    if !off.is_empty() {
        groups.push(MemberGroup { title: OFFLINE_TITLE.into(), members: off });
    }
    groups
}

/// Título do grupo dos que estão offline (a interface o reconhece por este texto).
pub const OFFLINE_TITLE: &str = "OFFLINE";

#[cfg(test)]
mod tests {
    use super::*;
    use novinho_proto::User;

    fn m(id: i64, name: &str, role: Role, online: bool) -> MemberInfo {
        MemberInfo {
            user: User { id, username: name.to_lowercase(), display_name: name.into(), role, avatar: None },
            online,
        }
    }

    #[test]
    fn initials_cases() {
        assert_eq!(initials("Eduardo Silva Souza"), "ES");
        assert_eq!(initials("bia"), "B");
        assert_eq!(initials("  ana   maria "), "AM");
        assert_eq!(initials("édson lima"), "ÉL");
        assert_eq!(initials(""), "?");
        assert_eq!(initials("   "), "?");
    }

    #[test]
    fn color_is_deterministic_and_varies() {
        assert_eq!(avatar_color(7), avatar_color(7));
        assert_ne!(avatar_color(1), avatar_color(2));
        assert_eq!(avatar_color(-3), avatar_color(-3)); // id negativo não pode entrar em pânico
    }

    #[test]
    fn color_varies_for_snowflake_like_ids() {
        // ids reais têm os 20 bits baixos (sequência) quase sempre zerados
        let colors: std::collections::HashSet<u32> =
            (1..=12i64).map(|k| avatar_color(k * 29_279_000_000_000_000 + (k << 20))).collect();
        assert!(colors.len() >= 4, "só {} cores distintas", colors.len());
    }

    #[test]
    fn online_by_role_then_one_offline_group() {
        let g = group_members(vec![
            m(1, "Zeca", Role::Owner, true),
            m(2, "Bia", Role::Admin, false),
            m(3, "carlos", Role::Member, false),
            m(4, "Ana", Role::Member, true),
            m(5, "bruno", Role::Member, true),
            m(6, "Dono Off", Role::Owner, false),
        ]);
        let titles: Vec<_> = g.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, ["DONO", "MEMBROS", "OFFLINE"]); // ADMIN sem ninguém online some
        let on: Vec<_> = g[1].members.iter().map(|x| x.user.display_name.as_str()).collect();
        assert_eq!(on, ["Ana", "bruno"]);
        let off: Vec<_> = g[2].members.iter().map(|x| x.user.display_name.as_str()).collect();
        assert_eq!(off, ["Bia", "carlos", "Dono Off"]); // A-Z, de qualquer cargo
    }

    #[test]
    fn everyone_offline_is_a_single_group() {
        let g = group_members(vec![m(1, "Zeca", Role::Owner, false), m(2, "Ana", Role::Member, false)]);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].title, "OFFLINE");
    }

    #[test]
    fn empty_groups_are_omitted() {
        let g = group_members(vec![m(1, "Zeca", Role::Owner, true)]);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].title, "DONO");
    }
}
