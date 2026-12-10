use super::*;
use crate::accounts::users::NewUser;
use crate::authz::roles::RoleChange;
use crate::authz::{Access, Role};
use crate::station::NewStation;

const KEY: [u8; 32] = [7; 32];
const T0: i64 = 1_000_000;

fn store() -> Store {
    Store::open(":memory:").unwrap()
}

fn user(store: &mut Store, name: &str, admin: bool) -> i64 {
    let new = NewUser {
        username: name.into(),
        password_hash: "$argon2id$fake".into(),
        is_admin: admin,
        totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
        totp_step: 1,
        recovery_hashes: vec![],
    };
    store.create_user(&new, 0).unwrap().id
}

fn delay_rows(store: &Store) -> i64 {
    store.conn.query_row("SELECT COUNT(*) FROM login_delays", [], |r| r.get(0)).unwrap()
}

#[test]
fn delays_double_from_the_third_failure_and_stop_at_the_cap() {
    let got: Vec<i64> = (0..10).map(|n| delay_after(n, CLIENT_CAP)).collect();
    assert_eq!(got, [0, 0, 0, 1, 2, 4, 8, 16, 32, 60]);
    assert_eq!(delay_after(i64::MAX, TOTP_CAP), 3600);
    assert_eq!(delay_after(15, TOTP_CAP), 3600);
}

#[test]
fn the_mac_keeps_its_parts_apart() {
    assert_ne!(login_mac(&KEY, &[b"bob1", b"2.3.4.5"]), login_mac(&KEY, &[b"bob", b"12.3.4.5"]));
    assert_ne!(login_mac(&KEY, &[b"x"]), login_mac(&[8; 32], &[b"x"]));
    let (a, name_a) = client_bucket(&KEY, "ana", "1.2.3.4");
    let (b, name_b) = client_bucket(&KEY, "ana", "5.6.7.8");
    assert_ne!(a, b);
    assert_eq!(name_a, name_b);
    assert!(!a.contains("ana") && !a.contains("1.2.3.4"));
}

#[test]
fn a_session_is_found_by_its_cookie_and_runs_out() {
    let mut s = store();
    let id = user(&mut s, "ana", false);
    let (cookie, session) = s.create_session(id, false, "c:x", false, T0).unwrap();
    assert_eq!(session.id_hash, hash_id(&cookie));
    assert_eq!(s.session(&cookie, T0 + 60).unwrap().unwrap().username, "ana");
    assert!(s.session_alive(&session.id_hash, T0 + 60).unwrap());
    // Used now and then, it still ends after 12 hours.
    let mut now = T0;
    while now < T0 + SESSION_MAX - SESSION_IDLE {
        now += SESSION_IDLE - 1;
        assert!(s.session(&cookie, now).unwrap().is_some(), "{now}");
    }
    assert!(s.session(&cookie, T0 + SESSION_MAX).unwrap().is_none());
    // Unused for 30 minutes.
    let (cookie, _) = s.create_session(id, false, "c:x", false, T0).unwrap();
    assert!(s.session(&cookie, T0 + SESSION_IDLE).unwrap().is_none());
    assert!(s.session("not a cookie", T0).unwrap().is_none());
}

#[test]
fn a_waiting_session_lasts_five_minutes_three_codes_and_is_never_alive() {
    let mut s = store();
    let id = user(&mut s, "ana", false);
    let (cookie, session) = s.create_session(id, true, "c:x", false, T0).unwrap();
    assert!(!s.session_alive(&session.id_hash, T0).unwrap());
    assert!(s.session(&cookie, T0 + PENDING_MAX - 1).unwrap().is_some());
    assert!(s.session(&cookie, T0 + PENDING_MAX).unwrap().is_none());

    let (cookie, session) = s.create_session(id, true, "c:x", false, T0).unwrap();
    assert!(!s.totp_failed(&session.id_hash).unwrap());
    assert!(!s.totp_failed(&session.id_hash).unwrap());
    assert!(s.totp_failed(&session.id_hash).unwrap());
    assert!(s.session(&cookie, T0).unwrap().is_none());
}

#[test]
fn one_waiting_session_without_a_device_per_user() {
    let mut s = store();
    let id = user(&mut s, "ana", false);
    let (first, _) = s.create_session(id, true, "c:x", false, T0).unwrap();
    let (by_device, _) = s.create_session(id, true, "d:x", true, T0).unwrap();
    let (full, _) = s.create_session(id, false, "c:x", false, T0).unwrap();
    let (second, _) = s.create_session(id, true, "c:y", false, T0).unwrap();
    assert!(s.session(&first, T0).unwrap().is_none());
    for cookie in [by_device, full, second] {
        assert!(s.session(&cookie, T0).unwrap().is_some());
    }
}

#[test]
fn a_reservation_holds_the_bucket_and_can_be_given_back() {
    let s = store();
    let (key, name) = client_bucket(&KEY, "ana", "1.2.3.4");
    assert_eq!(s.reserve_login(&key, Some(&name), T0).unwrap(), Delay::Taken { previous: 0 });
    // A second attempt at the same moment, also on a new bucket, waits.
    assert_eq!(s.reserve_login(&key, Some(&name), T0).unwrap(), Delay::Wait { seconds: 5 });
    s.release_login(&key, 0, T0).unwrap();
    assert!(matches!(s.reserve_login(&key, Some(&name), T0).unwrap(), Delay::Taken { .. }));
}

#[test]
fn failures_delay_the_bucket_and_a_good_code_clears_it() {
    let s = store();
    let key = "c:k";
    for n in 1..=3 {
        let now = T0 + n * 100;
        assert!(matches!(s.reserve_login(key, None, now).unwrap(), Delay::Taken { .. }));
        s.login_failed(key, CLIENT_CAP, now).unwrap();
    }
    let now = T0 + 300;
    assert_eq!(s.login_wait(key, now).unwrap(), Some(1));
    assert_eq!(s.reserve_login(key, None, now).unwrap(), Delay::Wait { seconds: 1 });
    // A good password gives the reservation back: the wait does not grow.
    let Delay::Taken { previous } = s.reserve_login(key, None, now + 1).unwrap() else { panic!() };
    s.release_login(key, previous, now + 1).unwrap();
    assert_eq!(s.login_wait(key, now + 1).unwrap(), None);
    s.login_cleared(key).unwrap();
    assert_eq!(delay_rows(&s), 0);
    // A slow attempt does not undo or shorten a delay set after its reservation.
    let late = "c:late";
    let Delay::Taken { previous } = s.reserve_login(late, None, T0).unwrap() else { panic!() };
    for _ in 0..5 {
        s.login_failed(late, CLIENT_CAP, T0 + 10).unwrap();
    }
    let wait = s.login_wait(late, T0 + 10).unwrap();
    assert!(wait.is_some());
    s.release_login(late, previous, T0).unwrap();
    assert_eq!(s.login_wait(late, T0 + 10).unwrap(), wait);
    s.login_failed(late, CLIENT_CAP, T0).unwrap();
    assert!(s.login_wait(late, T0 + 10).unwrap() >= wait);
    // A failure on a bucket with no row yet.
    s.login_failed("t:9", TOTP_CAP, T0).unwrap();
    assert_eq!(s.login_wait("t:9", T0).unwrap(), None);
}

#[test]
fn devices_belong_to_one_user() {
    let mut s = store();
    let ana = user(&mut s, "ana", false);
    let bob = user(&mut s, "bob", false);
    let cookie = s.create_device(ana, T0).unwrap();
    assert!(s.device_for(&hash_id(&cookie), ana, T0).unwrap());
    assert!(!s.device_for(&hash_id(&cookie), bob, T0).unwrap());
    assert!(!s.device_for(&cookie, ana, T0).unwrap(), "the stored form is the hash");
}

#[test]
fn a_new_password_forgets_devices_and_delays_and_closes_sessions() {
    let mut s = store();
    let ana = user(&mut s, "ana", false);
    let device = hash_id(&s.create_device(ana, T0).unwrap());
    s.login_failed(&device_bucket(&device), CLIENT_CAP, T0).unwrap();
    s.login_failed(&totp_bucket(ana), TOTP_CAP, T0).unwrap();
    let (key, name) = client_bucket(&KEY, "ana", "1.2.3.4");
    s.reserve_login(&key, Some(&name), T0).unwrap();
    let (cookie, _) = s.create_session(ana, false, &key, false, T0).unwrap();
    s.set_password("ana", "$argon2id$new").unwrap();
    assert!(!s.device_for(&device, ana, T0).unwrap());
    assert!(s.session(&cookie, T0).unwrap().is_none());
    // Only the client bucket is left: it has no user id, `unlock` clears it.
    assert_eq!(delay_rows(&s), 1);
    s.unlock(&KEY, "ana").unwrap();
    assert_eq!(delay_rows(&s), 0);
}

#[test]
fn unlock_clears_every_ip_of_a_name_and_works_for_unknown_names() {
    let mut s = store();
    let ana = user(&mut s, "ana", false);
    for ip in ["1.2.3.4", "5.6.7.8"] {
        let (key, name) = client_bucket(&KEY, "ana", ip);
        s.reserve_login(&key, Some(&name), T0).unwrap();
        s.login_failed(&key, CLIENT_CAP, T0).unwrap();
    }
    s.login_failed(&totp_bucket(ana), TOTP_CAP, T0).unwrap();
    let (other, other_name) = client_bucket(&KEY, "nobody", "1.2.3.4");
    s.reserve_login(&other, Some(&other_name), T0).unwrap();
    s.unlock(&KEY, "ana").unwrap();
    assert_eq!(delay_rows(&s), 1);
    s.unlock(&KEY, "nobody").unwrap();
    assert_eq!(delay_rows(&s), 0);
}

#[test]
fn the_clean_up_keeps_what_still_delays_and_treats_every_name_alike() {
    let mut s = store();
    user(&mut s, "ana", false);
    for name in ["ana", "nobody"] {
        let (key, name_key) = client_bucket(&KEY, name, "1.2.3.4");
        s.reserve_login(&key, Some(&name_key), T0).unwrap();
        for _ in 0..4 {
            s.login_failed(&key, CLIENT_CAP, T0).unwrap();
        }
        let (light, light_name) = client_bucket(&KEY, name, "5.6.7.8");
        s.reserve_login(&light, Some(&light_name), T0).unwrap();
        s.login_failed(&light, CLIENT_CAP, T0).unwrap();
    }
    s.delete_expired(T0).unwrap();
    assert_eq!(delay_rows(&s), 2, "one failure delays nothing");
    s.delete_expired(T0 + 100).unwrap();
    assert_eq!(delay_rows(&s), 2, "four failures are kept for a day");
    s.delete_expired(T0 + 24 * 60 * 60 + 1).unwrap();
    assert_eq!(delay_rows(&s), 0);
}

#[test]
fn stations_for_lists_only_what_a_user_sees() {
    let mut s = store();
    let root = user(&mut s, "root", true);
    let ana = user(&mut s, "ana", false);
    for slug in ["uno", "dos"] {
        s.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "es".into() }, 10).unwrap();
    }
    s.set_station_role("ana", "uno", Role::Viewer).unwrap();
    let seen = |s: &Store, id| s.stations_for(id).unwrap().into_iter().map(|(st, a)| (st.slug, a)).collect::<Vec<_>>();
    assert_eq!(seen(&s, ana), [("uno".to_string(), Access::Role(Role::Viewer))]);
    assert_eq!(seen(&s, root), [("dos".to_string(), Access::Admin), ("uno".to_string(), Access::Admin)]);
    assert!(seen(&s, 999).is_empty());
}

#[test]
fn role_changes_by_a_user_check_everything_in_the_transaction() {
    let mut s = store();
    let root = user(&mut s, "root", true);
    let boss = user(&mut s, "boss", false);
    let ana = user(&mut s, "ana", false);
    user(&mut s, "bob", false);
    s.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 10).unwrap();
    s.set_station_role("boss", "uno", Role::Manager).unwrap();
    s.set_station_role("ana", "uno", Role::Viewer).unwrap();

    // Giving a role closes nothing; lowering one does.
    let (ana_cookie, _) = s.create_session(ana, false, "c:x", false, T0).unwrap();
    assert_eq!(s.set_station_role_by(boss, "bob", "uno", Role::Manager).unwrap(), RoleChange::Done);
    let (bob_cookie, _) = s.create_session(s.get_user("bob").unwrap().unwrap().id, false, "c:x", false, T0).unwrap();
    assert_eq!(s.set_station_role_by(boss, "ana", "uno", Role::Manager).unwrap(), RoleChange::Done);
    assert!(s.session(&ana_cookie, T0).unwrap().is_some());
    assert_eq!(s.set_station_role_by(boss, "bob", "uno", Role::Viewer).unwrap(), RoleChange::Done);
    assert!(s.session(&bob_cookie, T0).unwrap().is_none());

    // Not one's own role; not an administrator; not an unknown user; not without Users.
    assert_eq!(s.set_station_role_by(boss, "boss", "uno", Role::Viewer).unwrap(), RoleChange::Forbidden);
    assert_eq!(s.remove_station_role_by(boss, "boss", "uno").unwrap(), RoleChange::Forbidden);
    assert_eq!(s.set_station_role_by(boss, "root", "uno", Role::Viewer).unwrap(), RoleChange::NotFound);
    assert_eq!(s.set_station_role_by(boss, "ghost", "uno", Role::Viewer).unwrap(), RoleChange::NotFound);
    assert_eq!(s.set_station_role_by(boss, "ana", "nope", Role::Viewer).unwrap(), RoleChange::NotFound);
    let viewer = s.get_user("bob").unwrap().unwrap().id;
    assert_eq!(s.set_station_role_by(viewer, "ana", "uno", Role::Viewer).unwrap(), RoleChange::Forbidden);

    // Removing closes the sessions; removing again finds nothing.
    let (ana_cookie, _) = s.create_session(ana, false, "c:x", false, T0).unwrap();
    assert_eq!(s.remove_station_role_by(root, "ana", "uno").unwrap(), RoleChange::Done);
    assert!(s.session(&ana_cookie, T0).unwrap().is_none());
    assert_eq!(s.remove_station_role_by(root, "ana", "uno").unwrap(), RoleChange::NotFound);

    // A manager who has just lost the role cannot use it any more.
    s.remove_station_role("boss", "uno").unwrap();
    assert_eq!(s.set_station_role_by(boss, "ana", "uno", Role::Viewer).unwrap(), RoleChange::NotFound);
}
