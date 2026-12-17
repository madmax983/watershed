//! The calibration desk: datum offsets, sign-off tickets and the
//! calibration book.
//!
//! A URL elicitation gives only the consent of the user to open a page. It
//! is not proof that the user signed off. The desk is that proof: a
//! hydrologist with a desk key signs off on the page, the desk records who,
//! and the tool reads the record.
//!
//! A ticket holds the values that the hydrologist signs off: the observed
//! stage and the datum offset. The agent sends them once, before the
//! sign-off URL is shown. The desk refuses other values after that.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};

use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};

use crate::access::{CallerId, HydrologistId};

/// The largest datum offset, in centimetres, either way.
pub const MAX_OFFSET_CM: i32 = 500;

/// The most open tickets the desk keeps for one caller. A new ticket past
/// this limit closes the oldest ticket of the same caller. One caller
/// cannot close the tickets of another caller.
pub const MAX_OPEN_TICKETS_PER_CALLER: usize = 16;

/// The length of a ticket, in bytes. The text form has two hex characters
/// for each byte.
pub const TICKET_BYTES: usize = 16;

/// Why the desk refuses a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeskError {
    /// The offset is outside `-500..=500` cm.
    #[error("the datum offset must be -{MAX_OFFSET_CM} to {MAX_OFFSET_CM} cm, not {0}")]
    OffsetRange(i64),
    /// The text is not a ticket.
    #[error("a sign-off ticket has 32 lowercase hex characters")]
    Ticket,
    /// The desk has no open ticket with this id for this station.
    #[error("the desk has no open sign-off ticket with this id")]
    UnknownTicket,
    /// The ticket is open, but nobody signed it off.
    #[error("the calibration has no sign-off")]
    NotSignedOff,
    /// The ticket has no values yet, so there is nothing to sign off.
    #[error("the calibration has no datum offset yet")]
    NoValues,
    /// The values differ from the values that the ticket holds.
    #[error(
        "the observed stage and the offset differ from the values on the ticket; \
         a hydrologist signs off only those values"
    )]
    ValuesChanged,
}

/// A datum offset, in centimetres. The value is `-500..=500`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i32")]
pub struct OffsetCm(i32);

impl OffsetCm {
    /// Make an offset.
    ///
    /// # Errors
    ///
    /// [`DeskError::OffsetRange`] when `cm` is outside `-500..=500`.
    pub fn new(cm: i64) -> Result<Self, DeskError> {
        i32::try_from(cm)
            .ok()
            .filter(|v| v.abs() <= MAX_OFFSET_CM)
            .map(Self)
            .ok_or(DeskError::OffsetRange(cm))
    }

    /// The offset in centimetres.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl TryFrom<i64> for OffsetCm {
    type Error = DeskError;

    fn try_from(cm: i64) -> Result<Self, DeskError> {
        Self::new(cm)
    }
}

impl From<OffsetCm> for i32 {
    fn from(offset: OffsetCm) -> Self {
        offset.0
    }
}

/// The id of one sign-off. It is 32 lowercase hex characters (128 random
/// bits), so a person cannot guess the sign-off page of another call.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SignOffTicket(String);

impl SignOffTicket {
    /// Make a ticket from random bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; TICKET_BYTES]) -> Self {
        let mut text = String::with_capacity(TICKET_BYTES * 2);
        for b in bytes {
            let _ = write!(text, "{b:02x}");
        }
        Self(text)
    }

    /// Read a ticket from its text form.
    ///
    /// # Errors
    ///
    /// [`DeskError::Ticket`] when the text is not 32 lowercase hex
    /// characters.
    pub fn parse(text: &str) -> Result<Self, DeskError> {
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        if text.len() == TICKET_BYTES * 2 && text.chars().all(hex) {
            Ok(Self(text.to_owned()))
        } else {
            Err(DeskError::Ticket)
        }
    }

    /// The ticket as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SignOffTicket {
    type Error = DeskError;

    fn try_from(text: String) -> Result<Self, DeskError> {
        Self::parse(&text)
    }
}

impl From<SignOffTicket> for String {
    fn from(ticket: SignOffTicket) -> Self {
        ticket.0
    }
}

/// The state of an open ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketStatus {
    /// Nobody signed it off yet.
    Open,
    /// A hydrologist signed it off.
    SignedOff,
}

/// The values of one calibration: what the hydrologist signs off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values {
    /// The stage that the reader saw on the staff gauge, in centimetres.
    pub observed_cm: u32,
    /// The datum offset.
    pub offset: OffsetCm,
}

impl Values {
    /// The observed stage plus the offset, in centimetres.
    #[must_use]
    pub fn corrected_cm(self) -> i64 {
        i64::from(self.observed_cm) + i64::from(self.offset.get())
    }
}

/// One finished calibration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calibration {
    /// The station.
    pub station: StationSlug,
    /// The hydrologist who signed off.
    pub signed_off_by: HydrologistId,
    /// The stage that the reader saw on the staff gauge, in centimetres.
    pub observed_cm: u32,
    /// The datum offset, in centimetres.
    pub offset_cm: i32,
    /// The observed stage plus the offset, in centimetres.
    pub corrected_cm: i64,
}

#[derive(Debug)]
struct Ticket {
    station: StationSlug,
    owner: CallerId,
    values: Option<Values>,
    signed_off_by: Option<HydrologistId>,
}

impl Ticket {
    const fn status(&self) -> TicketStatus {
        if self.signed_off_by.is_some() {
            TicketStatus::SignedOff
        } else {
            TicketStatus::Open
        }
    }
}

#[derive(Debug, Default)]
struct Book {
    tickets: HashMap<SignOffTicket, Ticket>,
    /// Tickets in the order they opened. It can hold closed tickets.
    order: VecDeque<SignOffTicket>,
    calibrations: HashMap<StationSlug, Calibration>,
}

/// The desk. Install one in the app state.
#[derive(Debug)]
pub struct GaugeDesk {
    public_url: String,
    book: Mutex<Book>,
}

impl GaugeDesk {
    /// Make a desk. `public_url` is the origin of the sign-off pages, for
    /// example `http://127.0.0.1:7000`.
    #[must_use]
    pub fn new(public_url: impl Into<String>) -> Self {
        let public_url = public_url.into().trim_end_matches('/').to_owned();
        Self {
            public_url,
            book: Mutex::new(Book::default()),
        }
    }

    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The URL of the sign-off page of `ticket`.
    #[must_use]
    pub fn sign_off_url(&self, ticket: &SignOffTicket) -> String {
        format!("{}/sign-off/{}", self.public_url, ticket.as_str())
    }

    /// The URL of the page that tells how to sign off. A call that cannot
    /// finish gets this URL and no ticket.
    #[must_use]
    pub fn start_url(&self) -> String {
        format!("{}/sign-off", self.public_url)
    }

    /// Open `ticket` for a calibration of `station` by `owner`.
    ///
    /// When `owner` holds [`MAX_OPEN_TICKETS_PER_CALLER`], the oldest ticket
    /// of `owner` closes. The tickets of other callers stay open.
    pub fn open(&self, ticket: &SignOffTicket, station: &StationSlug, owner: &CallerId) {
        let mut guard = self.book();
        let book = &mut *guard;
        book.order.retain(|t| book.tickets.contains_key(t));
        let of_owner = |b: &Book| b.tickets.values().filter(|t| &t.owner == owner).count();
        while of_owner(book) >= MAX_OPEN_TICKETS_PER_CALLER {
            let oldest = book
                .order
                .iter()
                .position(|t| book.tickets.get(t).is_some_and(|o| &o.owner == owner));
            let Some(gone) = oldest.and_then(|i| book.order.remove(i)) else {
                break;
            };
            book.tickets.remove(&gone);
        }
        book.order.push_back(ticket.clone());
        book.tickets.insert(
            ticket.clone(),
            Ticket {
                station: station.clone(),
                owner: owner.clone(),
                values: None,
                signed_off_by: None,
            },
        );
        drop(guard);
    }

    /// The number of open tickets.
    #[must_use]
    pub fn open_tickets(&self) -> usize {
        self.book().tickets.len()
    }

    /// The state of `ticket`, if it is open for `station`.
    #[must_use]
    pub fn status(&self, ticket: &SignOffTicket, station: &StationSlug) -> Option<TicketStatus> {
        self.book()
            .tickets
            .get(ticket)
            .filter(|t| &t.station == station)
            .map(Ticket::status)
    }

    /// The station of an open ticket.
    #[must_use]
    pub fn station_of(&self, ticket: &SignOffTicket) -> Option<StationSlug> {
        self.book().tickets.get(ticket).map(|t| t.station.clone())
    }

    /// Put the values of the calibration on `ticket`. The first values
    /// stay: the same values again are accepted, other values are not.
    ///
    /// # Errors
    ///
    /// [`DeskError::UnknownTicket`] when the ticket is not open for
    /// `station`, and [`DeskError::ValuesChanged`] when the ticket holds
    /// other values.
    pub fn set_values(
        &self,
        ticket: &SignOffTicket,
        station: &StationSlug,
        values: Values,
    ) -> Result<(), DeskError> {
        let mut book = self.book();
        let open = book
            .tickets
            .get_mut(ticket)
            .filter(|t| &t.station == station)
            .ok_or(DeskError::UnknownTicket)?;
        match open.values {
            None => open.values = Some(values),
            Some(held) if held == values => {}
            Some(_) => return Err(DeskError::ValuesChanged),
        }
        drop(book);
        Ok(())
    }

    /// The values on an open ticket, once the agent sent them.
    #[must_use]
    pub fn values(&self, ticket: &SignOffTicket) -> Option<Values> {
        self.book().tickets.get(ticket).and_then(|t| t.values)
    }

    /// `hydrologist` signs off `ticket` and the values it holds. Returns
    /// its station.
    ///
    /// # Errors
    ///
    /// [`DeskError::UnknownTicket`] when the ticket is not open, and
    /// [`DeskError::NoValues`] when it holds no values yet.
    pub fn sign_off(
        &self,
        ticket: &SignOffTicket,
        hydrologist: &HydrologistId,
    ) -> Result<StationSlug, DeskError> {
        let mut book = self.book();
        let open = book
            .tickets
            .get_mut(ticket)
            .ok_or(DeskError::UnknownTicket)?;
        if open.values.is_none() {
            return Err(DeskError::NoValues);
        }
        open.signed_off_by = Some(hydrologist.clone());
        let station = open.station.clone();
        drop(book);
        Ok(station)
    }

    /// Close `ticket` with no calibration.
    pub fn drop_ticket(&self, ticket: &SignOffTicket) {
        self.book().tickets.remove(ticket);
    }

    /// Finish a calibration. The ticket closes, so it is used once.
    ///
    /// # Errors
    ///
    /// [`DeskError::UnknownTicket`] when the ticket is not open for
    /// `station`, [`DeskError::NotSignedOff`] when nobody signed it off,
    /// and [`DeskError::ValuesChanged`] when `observed_cm` or `offset` is
    /// not the value that was signed off.
    pub fn complete(
        &self,
        ticket: &SignOffTicket,
        station: &StationSlug,
        observed_cm: u32,
        offset: OffsetCm,
    ) -> Result<Calibration, DeskError> {
        let mut book = self.book();
        let open = book
            .tickets
            .get(ticket)
            .filter(|t| &t.station == station)
            .ok_or(DeskError::UnknownTicket)?;
        let signed_off_by = open.signed_off_by.clone().ok_or(DeskError::NotSignedOff)?;
        let values = Values {
            observed_cm,
            offset,
        };
        if open.values != Some(values) {
            return Err(DeskError::ValuesChanged);
        }
        book.tickets.remove(ticket);
        let calibration = Calibration {
            station: station.clone(),
            signed_off_by,
            observed_cm,
            offset_cm: offset.get(),
            corrected_cm: values.corrected_cm(),
        };
        book.calibrations
            .insert(station.clone(), calibration.clone());
        drop(book);
        Ok(calibration)
    }

    /// The latest calibration of `station`.
    #[must_use]
    pub fn latest(&self, station: &StationSlug) -> Option<Calibration> {
        self.book().calibrations.get(station).cloned()
    }
}
