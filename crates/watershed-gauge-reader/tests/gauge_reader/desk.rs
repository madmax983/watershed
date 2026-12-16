//! The calibration desk: offsets, tickets, sign-off and the calibration book.

use basin::ids::StationSlug;
use watershed_gauge_reader::desk::{
    DeskError, GaugeDesk, MAX_OPEN_TICKETS, OffsetCm, SignOffTicket, TicketStatus,
};

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("slug")
}

fn ticket(byte: u8) -> SignOffTicket {
    SignOffTicket::from_bytes([byte; 16])
}

#[test]
fn an_offset_inside_the_range_is_valid() {
    assert_eq!(OffsetCm::new(0).map(OffsetCm::get), Ok(0));
    assert_eq!(OffsetCm::new(-12).map(OffsetCm::get), Ok(-12));
}

#[test]
fn the_offset_range_ends_at_plus_and_minus_500() {
    assert_eq!(OffsetCm::new(500).map(OffsetCm::get), Ok(500));
    assert_eq!(OffsetCm::new(-500).map(OffsetCm::get), Ok(-500));
    assert_eq!(OffsetCm::new(501), Err(DeskError::OffsetRange(501)));
    assert_eq!(OffsetCm::new(-501), Err(DeskError::OffsetRange(-501)));
    assert_eq!(
        OffsetCm::new(i64::MAX),
        Err(DeskError::OffsetRange(i64::MAX))
    );
}

#[test]
fn a_ticket_is_32_hex_characters_and_parses_back() {
    let t = ticket(0xab);
    assert_eq!(t.as_str(), "ab".repeat(16));
    assert_eq!(SignOffTicket::parse(t.as_str()), Ok(t));
}

#[test]
fn a_ticket_that_is_not_32_lowercase_hex_characters_is_refused() {
    for bad in [
        "",
        "ab",
        &"AB".repeat(16),
        &"zz".repeat(16),
        &"a".repeat(33),
    ] {
        assert_eq!(SignOffTicket::parse(bad), Err(DeskError::Ticket), "{bad:?}");
    }
}

#[test]
fn the_sign_off_url_names_the_ticket() {
    let desk = GaugeDesk::new("http://127.0.0.1:7000");
    assert_eq!(
        desk.sign_off_url(&ticket(1)),
        format!("http://127.0.0.1:7000/sign-off/{}", "01".repeat(16))
    );
}

#[test]
fn a_calibration_completes_only_after_the_sign_off() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(2);
    desk.open(&t, &station);
    assert_eq!(desk.status(&t, &station), Some(TicketStatus::Open));
    let offset = OffsetCm::new(-7).expect("offset");
    assert_eq!(
        desk.complete(&t, &station, 120, offset),
        Err(DeskError::NotSignedOff)
    );
    assert_eq!(desk.sign_off(&t), Ok(station.clone()));
    assert_eq!(desk.status(&t, &station), Some(TicketStatus::SignedOff));
    let done = desk.complete(&t, &station, 120, offset).expect("complete");
    assert_eq!(done.station, station);
    assert_eq!(done.observed_cm, 120);
    assert_eq!(done.offset_cm, -7);
    assert_eq!(done.corrected_cm, 113);
    assert_eq!(desk.latest(&station), Some(done));
}

#[test]
fn a_ticket_is_used_once() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(3);
    desk.open(&t, &station);
    desk.sign_off(&t).expect("sign off");
    let offset = OffsetCm::new(1).expect("offset");
    desk.complete(&t, &station, 10, offset).expect("first");
    assert_eq!(desk.status(&t, &station), None);
    assert_eq!(
        desk.complete(&t, &station, 10, offset),
        Err(DeskError::UnknownTicket)
    );
}

#[test]
fn a_ticket_belongs_to_one_station() {
    let desk = GaugeDesk::new("http://localhost");
    let t = ticket(4);
    desk.open(&t, &slug("upper-ford"));
    desk.sign_off(&t).expect("sign off");
    let other = slug("lower-weir");
    assert_eq!(desk.status(&t, &other), None);
    assert_eq!(
        desk.complete(&t, &other, 1, OffsetCm::new(0).expect("offset")),
        Err(DeskError::UnknownTicket)
    );
}

#[test]
fn an_unknown_ticket_cannot_be_signed_off() {
    let desk = GaugeDesk::new("http://localhost");
    assert_eq!(desk.sign_off(&ticket(5)), Err(DeskError::UnknownTicket));
}

#[test]
fn a_dropped_ticket_is_gone() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(6);
    desk.open(&t, &station);
    desk.drop_ticket(&t);
    assert_eq!(desk.status(&t, &station), None);
}

#[test]
fn a_negative_corrected_stage_is_kept() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("dry-gully");
    let t = ticket(7);
    desk.open(&t, &station);
    desk.sign_off(&t).expect("sign off");
    let done = desk
        .complete(&t, &station, 3, OffsetCm::new(-500).expect("offset"))
        .expect("complete");
    assert_eq!(done.corrected_cm, -497);
}

fn numbered(n: usize) -> SignOffTicket {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&(n as u64).to_be_bytes());
    SignOffTicket::from_bytes(bytes)
}

#[test]
fn the_desk_keeps_at_most_max_open_tickets_and_drops_the_oldest() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    for n in 0..MAX_OPEN_TICKETS {
        desk.open(&numbered(n), &station);
    }
    assert_eq!(
        desk.status(&numbered(0), &station),
        Some(TicketStatus::Open)
    );
    desk.open(&numbered(MAX_OPEN_TICKETS), &station);
    assert_eq!(desk.status(&numbered(0), &station), None, "the oldest goes");
    assert_eq!(
        desk.status(&numbered(1), &station),
        Some(TicketStatus::Open)
    );
    assert_eq!(
        desk.status(&numbered(MAX_OPEN_TICKETS), &station),
        Some(TicketStatus::Open)
    );
}
