//! Inline ray queries ([`Shader::ray_query_opaque`], [`Shader::rtas_handle`]):
//! the DXIL they make passes the validator, with the structure declared as
//! the HLSL compiler declares one.

use super::bitcode::{Attr, Term};
use super::shader::{SLOT_RTAS, Shader, is_rtas_slot};
use super::validator::Validator;

/// RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH.
const OPAQUE_FIRST_HIT: u32 = 0x1 | 0x4;

/// A compute program of one thread: a ray down the z axis against
/// `t<SLOT_RTAS + k>` of each structure in `views`, and each hit and t
/// stored to the root UAV `u0`.
fn traced(views: &[u8]) -> Vec<u8> {
    traced_through(views, |s, k| s.rtas_handle(SLOT_RTAS + k))
}

fn traced_through(
    views: &[u8],
    structure_of: impl Fn(&mut Shader, u8) -> super::bitcode::V,
) -> Vec<u8> {
    let mut s = Shader::new(false);
    s.threads = Some([1, 1, 1]);
    let out = s.root_uav_handle(0);
    let mut c = s.entry;
    for (n, &k) in views.iter().enumerate() {
        let structure = structure_of(&mut s, k);
        let f = |s: &mut Shader, v: f32| s.m.f32(v.to_bits());
        let origin = [f(&mut s, 0.0), f(&mut s, 0.0), f(&mut s, -10.0)];
        let direction = [f(&mut s, 0.0), f(&mut s, 0.0), f(&mut s, 1.0)];
        let (tmin, tmax) = (f(&mut s, 0.0), f(&mut s, 100.0));
        let (done, hit, t) = s.ray_query_opaque(
            c,
            structure,
            OPAQUE_FIRST_HIT,
            0x40,
            origin,
            tmin,
            direction,
            tmax,
        );
        let (one, zero) = (s.m.i32(1), s.m.i32(0));
        let hit = s.m.select(done, hit, one, zero);
        let t = s.m.cast(done, super::bitcode::Cast::Bitcast, t, s.t.i32);
        let (iu, mask, align) = (s.m.undef(s.t.i32), s.m.i8(3), s.m.i32(4));
        let at = s.m.i32(8 * n as u32);
        let void = s.t.void;
        s.op(
            done,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[out, at, iu, hit, t, iu, iu, mask, align],
        );
        c = done;
    }
    s.m.terminate(c, Term::Ret);
    s.finish()
}

fn validator() -> Validator {
    Validator::load(Validator::default_path().as_deref())
        .expect("dxil.dll (VICTORY_DXIL) is needed to check ray queries")
}

#[test]
fn structures_are_the_four_slots_from_248() {
    assert!(!is_rtas_slot(247));
    assert!((248..252).all(is_rtas_slot));
    assert!(!is_rtas_slot(252) && !is_rtas_slot(super::shader::SLOT_FAULTS));
}

#[test]
fn an_opaque_ray_query_validates() {
    let mut dxil = traced(&[0]);
    validator()
        .validate(&mut dxil)
        .expect("DXIL validation failed");
}

#[test]
fn two_structures_are_two_root_views() {
    let mut dxil = traced(&[0, 1]);
    validator()
        .validate(&mut dxil)
        .expect("DXIL validation failed");
}

/// The validator does look: a raw buffer traced against is refused.
#[test]
fn a_raw_buffer_is_no_structure() {
    let mut dxil = traced_through(&[0], |s, _| s.root_srv_handle(10));
    assert!(validator().validate(&mut dxil).is_err());
}
