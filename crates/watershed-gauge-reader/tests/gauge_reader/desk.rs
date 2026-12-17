//! The calibration desk: offsets, tickets, sign-off and the calibration book.

use basin::ids::StationSlug;
use watershed_gauge_reader::access::{CallerId, HydrologistId};
use watershed_gauge_reader::desk::{
    DeskError, GaugeDesk, MAX_OPEN_TICKETS_PER_CALLER, OffsetCm, SignOffTicket, TicketStatus,
    Values,
};

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("slug")
}

fn ada() -> CallerId {
    CallerId::new("ada").expect("caller")
}

fn grace() -> HydrologistId {
    HydrologistId::new("grace").expect("hydrologist")
}

fn ticket(byte: u8) -> SignOffTicket {
    SignOffTicket::from_bytes([byte; 16])
}

fn values(observed_cm: u32, offset_cm: i64) -> Values {
    Values {
        observed_cm,
        offset: OffsetCm::new(offset_cm).expect("offset"),
    }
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
    desk.open(&t, &station, &ada());
    desk.set_values(&t, &station, values(120, -7))
        .expect("values");
    assert_eq!(desk.status(&t, &station), Some(TicketStatus::Open));
    let offset = OffsetCm::new(-7).expect("offset");
    assert_eq!(
        desk.complete(&t, &station, 120, offset),
        Err(DeskError::NotSignedOff)
    );
    assert_eq!(desk.sign_off(&t, &grace()), Ok(station.clone()));
    assert_eq!(desk.status(&t, &station), Some(TicketStatus::SignedOff));
    let done = desk.complete(&t, &station, 120, offset).expect("complete");
    assert_eq!(done.station, station);
    assert_eq!(done.signed_off_by, grace());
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
    desk.open(&t, &station, &ada());
    desk.set_values(&t, &station, values(10, 1))
        .expect("values");
    desk.sign_off(&t, &grace()).expect("sign off");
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
    desk.open(&t, &slug("upper-ford"), &ada());
    desk.set_values(&t, &slug("upper-ford"), values(1, 0))
        .expect("values");
    assert_eq!(
        desk.set_values(&t, &slug("lower-weir"), values(1, 0)),
        Err(DeskError::UnknownTicket)
    );
    desk.sign_off(&t, &grace()).expect("sign off");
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
    assert_eq!(
        desk.sign_off(&ticket(5), &grace()),
        Err(DeskError::UnknownTicket)
    );
}

#[test]
fn a_dropped_ticket_is_gone() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(6);
    desk.open(&t, &station, &ada());
    desk.drop_ticket(&t);
    assert_eq!(desk.status(&t, &station), None);
}

#[test]
fn a_negative_corrected_stage_is_kept() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("dry-gully");
    let t = ticket(7);
    desk.open(&t, &station, &ada());
    desk.set_values(&t, &station, values(3, -500))
        .expect("values");
    desk.sign_off(&t, &grace()).expect("sign off");
    let done = desk
        .complete(&t, &station, 3, OffsetCm::new(-500).expect("offset"))
        .expect("complete");
    assert_eq!(done.corrected_cm, -497);
}

#[test]
fn a_ticket_with_no_values_cannot_be_signed_off() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(8);
    desk.open(&t, &station, &ada());
    assert_eq!(desk.values(&t), None);
    assert_eq!(desk.sign_off(&t, &grace()), Err(DeskError::NoValues));
    assert_eq!(desk.status(&t, &station), Some(TicketStatus::Open));
}

/// Review round 2: the hydrologist signs off the values on the ticket.
/// The first values stay; other values are refused, before and after the
/// sign-off, and so is a completion with other values.
#[test]
fn the_values_on_a_ticket_do_not_change() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let t = ticket(9);
    desk.open(&t, &station, &ada());
    desk.set_values(&t, &station, values(120, -7))
        .expect("values");
    desk.set_values(&t, &station, values(120, -7))
        .expect("the same values again");
    assert_eq!(
        desk.set_values(&t, &station, values(120, 300)),
        Err(DeskError::ValuesChanged)
    );
    desk.sign_off(&t, &grace()).expect("sign off");
    assert_eq!(
        desk.set_values(&t, &station, values(120, 300)),
        Err(DeskError::ValuesChanged)
    );
    for (observed, offset) in [(120, 300), (121, -7)] {
        assert_eq!(
            desk.complete(
                &t,
                &station,
                observed,
                OffsetCm::new(offset).expect("offset")
            ),
            Err(DeskError::ValuesChanged)
        );
    }
    assert_eq!(desk.values(&t), Some(values(120, -7)));
    let done = desk
        .complete(&t, &station, 120, OffsetCm::new(-7).expect("offset"))
        .expect("complete");
    assert_eq!(done.corrected_cm, 113);
}

fn numbered(n: usize) -> SignOffTicket {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&(n as u64).to_be_bytes());
    SignOffTicket::from_bytes(bytes)
}

#[test]
fn the_desk_keeps_at_most_max_open_tickets_per_caller_and_drops_the_oldest_of_that_caller() {
    let desk = GaugeDesk::new("http://localhost");
    let station = slug("upper-ford");
    let mallory = CallerId::new("mallory").expect("caller");
    desk.open(&numbered(0), &station, &ada());
    for n in 1..=MAX_OPEN_TICKETS_PER_CALLER {
        desk.open(&numbered(n), &station, &mallory);
    }
    assert_eq!(
        desk.status(&numbered(1), &station),
        Some(TicketStatus::Open)
    );
    // One more for Mallory closes her oldest ticket, not the ticket of Ada.
    let last = MAX_OPEN_TICKETS_PER_CALLER + 1;
    desk.open(&numbered(last), &station, &mallory);
    assert_eq!(desk.status(&numbered(1), &station), None, "her oldest goes");
    assert_eq!(
        desk.status(&numbered(0), &station),
        Some(TicketStatus::Open),
        "the ticket of another caller stays"
    );
    assert_eq!(
        desk.status(&numbered(last), &station),
        Some(TicketStatus::Open)
    );
    assert_eq!(desk.open_tickets(), MAX_OPEN_TICKETS_PER_CALLER + 1);
}
