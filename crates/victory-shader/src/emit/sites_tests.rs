//! The listed walks of a container as host ray queries ([`super::sites`]):
//! the program translates with them, binds a host structure per view, and
//! passes the validator. Needs the title's containers, which are not in
//! the repository: `VICTORY_HOST_RT_CONTAINERS=<dir>` holding
//! `<hash>.cdxil` (`run.sh shaders` with `VICTORY_DUMP_HASHES`).

use super::shader::{SLOT_RTAS, USER_RTAS};
use super::{sites, translate, validator};
use crate::native::RootType;

fn container(hash: &str) -> Option<Vec<u8>> {
    let dir = crate::envs::var_os("VICTORY_HOST_RT_CONTAINERS")?;
    std::fs::read(std::path::Path::new(&dir).join(format!("{hash}.cdxil"))).ok()
}

#[test]
#[ignore = "needs the title's containers: VICTORY_HOST_RT_CONTAINERS=<dir>"]
fn the_two_shadow_walks_become_queries_against_two_structures() {
    let Some(c) = container("f607780aa8e502d0") else {
        eprintln!("no container: skipped");
        return;
    };
    let plain = translate(&c).expect("the program translates with its walks");
    assert!(!plain.root_srvs.iter().any(|&s| s >= SLOT_RTAS && s < SLOT_RTAS + 4));
    let mut q = sites::with_sites(|| translate(&c)).expect("the program translates");
    let rtas: Vec<u8> = q.root_srvs.iter().copied().filter(|&s| s >= SLOT_RTAS).collect();
    assert_eq!(rtas, [SLOT_RTAS, SLOT_RTAS + 1], "one host structure per view");
    let kinds: Vec<(u32, u8, u32)> = q
        .user_data
        .iter()
        .filter_map(|u| match u.root {
            RootType::Other(k) if (USER_RTAS..USER_RTAS + 4).contains(&k) => {
                Some((k - USER_RTAS, u.slot, u.dword))
            }
            _ => None,
        })
        .collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    // The views at table +0x80 and +0x60 (dwords 32 and 24) of one table.
    assert_eq!((kinds[0].0, kinds[0].2), (0, 32), "{kinds:?}");
    assert_eq!((kinds[1].0, kinds[1].2), (1, 24), "{kinds:?}");
    assert_eq!(kinds[0].1, kinds[1].1);
    let v = validator::Validator::load(validator::Validator::default_path().as_deref());
    v.expect("dxil.dll (VICTORY_DXIL)")
        .validate(&mut q.dxil)
        .expect("DXIL validation failed");
}

