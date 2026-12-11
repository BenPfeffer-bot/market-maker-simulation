//! Switches and flies of bonds (`switches`, iotas spec §4): a book per pair (a fly: per three)
//! of bonds of one issuer on one index, maturities consecutive, in bp of yield (real or nominal)
//! or of cash breakeven. Its fills book its bonds at cash prices, DV01-neutral at their mids
//! ([`switch_leg_px`], [`switch_faces`]); a breakeven switch books each breakeven as its screen
//! would.

use infl_core::BondSwitch;
use infl_core::bond_trade::{switch_faces, switch_leg_px};

use super::*;

/// Width of a switch's screen, bp (D): a bond's, a breakeven's; a fly's half as wide again.
const SWITCH_WIDTH_BP: f64 = 1.0;
const BE_SWITCH_WIDTH_BP: f64 = 1.5;
const FLY_WIDTH_FACTOR: f64 = 1.5;

/// A switch's screen.
#[derive(Clone, Debug)]
pub(super) struct SwitchBook {
    switch: BondSwitch,
    /// Typed and shown without the book's suffix: `OATEI29/36`.
    code: String,
    /// The screens of its bonds, short to long, and their coefficients in its price.
    legs: Vec<(usize, i64)>,
    book: OrderBook,
    /// Mid without the player's orders at the end of a step, eighths (the sheet's at first).
    last_mid_bp8: f64,
    width_bp: f64,
    size_mm: i64,
}

/// The switches of a session, their resting orders and what each party holds of them.
#[derive(Clone, Debug, Default)]
pub(super) struct Switches {
    books: Vec<SwitchBook>,
    /// Owner and switch of each resting order.
    owner: BTreeMap<u64, (Party, usize)>,
    /// Held by party and switch, mm of the long, `Buy` positive.
    held: BTreeMap<(Party, usize), i64>,
}

/// A switch's screen as the desk sees it, prices in the switch's terms: its bid buys it.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchScreen {
    pub switch: BondSwitch,
    /// With the book's suffix: `OATEI29/36BE`.
    pub code: String,
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
    pub sheet_bp: f64,
    pub width_bp: f64,
    pub size_mm: i64,
    /// The player's, mm of the long.
    pub held_mm: i64,
}

impl BondDesk {
    /// A switch on each pair of consecutive maturities of a family, a fly on each three: the
    /// linkers of one issuer on one index (in real yield and in breakeven), the nominals of one
    /// issuer with the nominal book.
    pub(super) fn add_switches(&mut self) {
        let mut families: BTreeMap<(bool, String, String), Vec<usize>> = BTreeMap::new();
        for (k, s) in self.screens.iter().enumerate() {
            let b = &self.terms[s.bond];
            let index = b.indexation.as_ref().map(|x| format!("{:?}", x.index));
            let key = (
                index.is_some(),
                format!("{:?}", b.issuer),
                index.unwrap_or_default(),
            );
            families.entry(key).or_default().push(k);
        }
        for ((linkers, ..), mut ks) in families {
            ks.sort_by_key(|&k| self.terms[self.screens[k].bond].maturity);
            let books: &[BondBook] = match linkers {
                true => &[BondBook::Linker, BondBook::Breakeven],
                false => &[BondBook::Linker],
            };
            for &book in books {
                for pair in ks.windows(2) {
                    self.add_switch(&[(pair[0], -1), (pair[1], 1)], book);
                }
                for three in ks.windows(3) {
                    self.add_switch(&[(three[0], -1), (three[1], 2), (three[2], -1)], book);
                }
            }
        }
    }

    fn add_switch(&mut self, legs: &[(usize, i64)], book: BondBook) {
        let id = |k: usize| self.id(self.screens[k].bond);
        let code = |k: usize| self.terms[self.screens[k].bond].code.clone();
        let years = |k: usize| code(k)[code(k).len() - 2..].to_owned();
        let switch = BondSwitch {
            short: id(legs[0].0),
            belly: (legs.len() == 3).then(|| id(legs[1].0)),
            long: id(legs[legs.len() - 1].0),
            book,
        };
        let rest: Vec<String> = legs[1..].iter().map(|&(k, _)| years(k)).collect();
        let width_bp = match book {
            BondBook::Breakeven => BE_SWITCH_WIDTH_BP,
            _ => SWITCH_WIDTH_BP,
        } * if legs.len() == 3 {
            FLY_WIDTH_FACTOR
        } else {
            1.0
        };
        let size_mm = legs.iter().map(|&(k, _)| self.screens[k].size_mm).min();
        let mut s = SwitchBook {
            switch,
            code: format!("{}/{}", code(legs[0].0), rest.join("/")),
            legs: legs.to_vec(),
            book: OrderBook::default(),
            last_mid_bp8: 0.0,
            width_bp,
            size_mm: size_mm.expect("legs"),
        };
        s.last_mid_bp8 = self.switch_sheet_bp(&s) * 8.0;
        self.switches.books.push(s);
    }

    /// The sheet's level of a switch, bp.
    fn switch_sheet_bp(&self, s: &SwitchBook) -> f64 {
        let book = s.switch.book;
        let legs = s.legs.iter();
        legs.map(|&(k, c)| c as f64 * self.sheet_bp(k, book)).sum()
    }

    fn switch_mid_bp8(&self, n: usize) -> f64 {
        let s = &self.switches.books[n];
        s.book
            .mid_excluding_bp8(Party::Player)
            .unwrap_or(s.last_mid_bp8)
    }

    fn switch_held(&self, who: Party, n: usize) -> i64 {
        self.switches.held.get(&(who, n)).copied().unwrap_or(0)
    }

    /// The bonds an order of `size_mm` on a switch moves, `sign` the switch's side: (place in
    /// the universe, face mm), a breakeven switch's comparators with their linkers.
    pub(super) fn switch_legs(&self, n: usize, sign: i64, size_mm: i64) -> Vec<(usize, i64)> {
        let s = &self.switches.books[n];
        let bonds: Vec<usize> = s.legs.iter().map(|&(k, _)| self.screens[k].bond).collect();
        let coefs: Vec<i64> = s.legs.iter().map(|l| l.1).collect();
        let dv01: Vec<f64> = bonds.iter().map(|&i| self.dv01_per_mm(i)).collect();
        let faces = switch_faces(size_mm, &dv01, &coefs);
        let mut out = Vec::new();
        for (j, &(k, c)) in s.legs.iter().enumerate() {
            let face = sign * c.signum() * faces[j];
            out.push((bonds[j], face));
            if let (BondBook::Breakeven, Some(ci)) = (s.switch.book, self.screens[k].comparator) {
                let mm = comparator_mm(faces[j], dv01[j], self.dv01_per_mm(ci));
                out.push((ci, -face.signum() * mm));
            }
        }
        out
    }

    /// What dealer number `j` wants on a switch: (book side, price, size) of each side.
    fn switch_quotes(&self, n: usize, j: usize, who: Party, wide: bool) -> Vec<(Side, Bp8, i64)> {
        let s = &self.switches.books[n];
        let position = book_side(s.switch.book, Side::Buy).sign() * self.switch_held(who, n);
        let at = (self.switch_sheet_bp(s), s.width_bp, s.size_mm);
        quarter_quotes(at, position, j, wide)
    }

    pub(super) fn switch_of(&self, switch: BondSwitch) -> Option<usize> {
        let books = self.switches.books.iter();
        books.into_iter().position(|s| s.switch == switch)
    }
}

impl<S: MarketDataSource> Sim<S> {
    /// With `on`, the bonds of a family have switches (iotas spec §4); needs the bonds, and
    /// the nominal switches the nominal book, set before. Off leaves the session as it was. To
    /// be called before the session starts.
    pub fn with_switches(mut self, on: bool) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        if on {
            let d = self.bonds.as_mut().ok_or("the switches need the bonds")?;
            d.add_switches();
        }
        Ok(self)
    }

    /// The switches have books in this session.
    pub fn switches_on(&self) -> bool {
        self.bonds
            .as_ref()
            .is_some_and(|d| !d.switches.books.is_empty())
    }

    /// The switches' screens, in the order of their families.
    pub fn switch_screens(&self) -> Vec<SwitchScreen> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let books = d.switches.books.iter().enumerate();
        books
            .map(|(n, s)| {
                let book = s.switch.book;
                SwitchScreen {
                    switch: s.switch,
                    code: format!("{}{}", s.code, book.suffix()),
                    bid: s.book.best(book_side(book, Side::Buy)),
                    offer: s.book.best(book_side(book, Side::Sell)),
                    sheet_bp: d.switch_sheet_bp(s),
                    width_bp: s.width_bp,
                    size_mm: s.size_mm,
                    held_mm: d.switch_held(Party::Player, n),
                }
            })
            .collect()
    }

    pub(super) fn update_switch_mids(&mut self) {
        let Some(d) = &mut self.bonds else { return };
        for s in &mut d.switches.books {
            if let Some(mid) = s.book.mid_excluding_bp8(Party::Player) {
                s.last_mid_bp8 = mid;
            }
        }
    }

    /// Each quoting dealer replaces, on each switch, the side whose price or size changed.
    pub(super) fn switch_dealers_quote(&mut self, dealers: &[Party], wide: bool) {
        let n = self.bonds.as_ref().map_or(0, |d| d.switches.books.len());
        for n in 0..n {
            for (j, &who) in dealers.iter().enumerate() {
                let Some(d) = &self.bonds else { return };
                let wanted = d.switch_quotes(n, j, who, wide);
                let live = d.switches.books[n].book.orders_of(who);
                let (cancel, post) = requotes(&wanted, &live);
                for id in cancel {
                    let _ = self.cancel_bond(who, id);
                }
                for (side, px, mm) in post {
                    let _ = self.post_switch(who, n, side, px, mm);
                }
            }
        }
    }

    /// Posts on a switch's book, `side` the book's.
    fn post_switch(
        &mut self,
        by: Party,
        n: usize,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let order_id = self.next_order_id + 1;
        let order = Order {
            id: order_id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let d = self.bonds.as_mut().ok_or("no bonds in this session")?;
        let s = &mut d.switches.books[n];
        let switch = s.switch;
        let (fills, rest) = s.book.add(order).map_err(|e| e.to_string())?;
        if rest.is_some() {
            d.switches.owner.insert(order_id, (by, n));
        }
        self.next_order_id = order_id;
        self.emit(Event::SwitchOrder {
            order_id,
            by,
            switch,
            side: book_side(switch.book, side),
            px,
            size_mm,
        });
        self.record_switch_fills(n, &fills);
        Ok(())
    }

    /// Cancels a resting switch order, if it is one: `None` when it is not.
    pub(super) fn cancel_switch(
        &mut self,
        by: Party,
        order_id: u64,
    ) -> Option<Result<(), VenueError>> {
        let d = self.bonds.as_mut()?;
        let &(owner, n) = d.switches.owner.get(&order_id)?;
        if owner != by {
            return Some(Err(VenueError::NotYourOrder(order_id)));
        }
        d.switches.books[n].book.cancel(order_id);
        d.switches.owner.remove(&order_id);
        self.emit(Event::BondCancel { order_id });
        Some(Ok(()))
    }

    pub(super) fn is_switch_order(&self, order_id: u64) -> bool {
        let d = self.bonds.as_ref();
        d.is_some_and(|d| d.switches.owner.contains_key(&order_id))
    }

    /// Books the fills of one order on a switch: its bonds at the prices and faces of
    /// [`switch_leg_px`] and [`switch_faces`], a breakeven switch's comparators as on their
    /// breakevens' screens.
    fn record_switch_fills(&mut self, n: usize, fills: &[Fill]) {
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let d = self.bonds.as_mut().expect("bonds on");
            let s = &d.switches.books[n];
            let (switch, legs_k) = (s.switch, s.legs.clone());
            let book = switch.book;
            let side = book_side(book, f.aggressor_side);
            let sign = side.sign();
            let (who, other) = (f.aggressor, f.passive);
            let coefs: Vec<i64> = legs_k.iter().map(|l| l.1).collect();
            let mids: Vec<f64> = legs_k.iter().map(|&(k, _)| d.mid_bp8(k, book)).collect();
            let px = switch_leg_px(&mids, &coefs, f.px);
            let bonds: Vec<usize> = legs_k.iter().map(|&(k, _)| d.screens[k].bond).collect();
            let dv01: Vec<f64> = bonds.iter().map(|&i| d.dv01_per_mm(i)).collect();
            let faces = switch_faces(f.size_mm, &dv01, &coefs);
            let leg = |d: &BondDesk, i: usize, y: Bp8, mm: i64| -> BondLeg {
                cash_leg(d.id(i), &d.flows[i], y, d.ratio[i], mm).expect("a face prices")
            };
            let mut legs = Vec::new();
            for (j, &(k, c)) in legs_k.iter().enumerate() {
                let (i, s) = (bonds[j], sign * c.signum());
                let comparator = d.screens[k]
                    .comparator
                    .filter(|_| book == BondBook::Breakeven);
                let Some(ci) = comparator else {
                    let l = leg(d, i, px[j], faces[j]);
                    d.add_face(who, i, s * l.face_mm);
                    d.add_face(other, i, -s * l.face_mm);
                    d.add_cash(who, -s * l.cash_cents);
                    d.add_cash(other, s * l.cash_cents);
                    legs.push(l);
                    continue;
                };
                // As on the breakeven's screen: the comparator at its book's mid with the
                // nominal book, else the linker at its own.
                let (yl, yc) = match d.screen_of(ci) {
                    Some(kc) => {
                        breakeven_leg_yields_on_comparator(d.mid_bp8(kc, BondBook::Linker), px[j])
                    }
                    None => breakeven_leg_yields(d.mid_bp8(k, BondBook::Linker), px[j]),
                };
                let mm = comparator_mm(faces[j], dv01[j], d.dv01_per_mm(ci));
                let (l, c) = (leg(d, i, yl, faces[j]), leg(d, ci, yc, mm));
                d.add_face(who, i, s * l.face_mm);
                d.add_face(other, i, -s * l.face_mm);
                d.add_face(who, ci, -s * c.face_mm);
                d.add_face(other, ci, s * c.face_mm);
                d.add_cash(who, s * (c.cash_cents - l.cash_cents));
                d.add_cash(other, -s * (c.cash_cents - l.cash_cents));
                legs.extend([l, c]);
            }
            *d.switches.held.entry((who, n)).or_default() += sign * f.size_mm;
            *d.switches.held.entry((other, n)).or_default() -= sign * f.size_mm;
            if who == Party::Player || other == Party::Player {
                d.player_fills = (d.player_fills.0 + 1, d.player_fills.1 + f.size_mm);
            }
            if d.switches.books[n].book.get(f.passive_order).is_none() {
                d.switches.owner.remove(&f.passive_order);
            }
            self.emit(Event::SwitchTrade {
                trade_id,
                switch,
                aggressor: who,
                aggressor_side: side,
                passive: other,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
                legs,
            });
        }
    }

    // ---------- the player's ----------

    /// The switch typed by the player (`OATEI29/36`, with the book of its suffix).
    fn player_switch(&self, code: &str, book: BondBook) -> Result<usize, String> {
        let d = self.bonds.as_ref().ok_or("no bonds in this session")?;
        if d.switches.books.is_empty() {
            return Err("no switches in this session (play with --switches)".into());
        }
        let books = d.switches.books.iter();
        let found = books
            .into_iter()
            .position(|s| s.code == code && s.switch.book == book);
        found.ok_or_else(|| {
            let all: Vec<String> = self.switch_screens().into_iter().map(|s| s.code).collect();
            format!(
                "unknown switch {code}{} ({})",
                book.suffix(),
                all.join(", ")
            )
        })
    }

    /// The legs of the player's resting switch orders: (place in the universe, face mm).
    pub(super) fn player_switch_pending(&self) -> Vec<(usize, i64)> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let books = d.switches.books.iter().enumerate();
        books
            .flat_map(|(n, s)| {
                let orders = s.book.orders_of(Party::Player);
                orders.into_iter().flat_map(move |o| {
                    let sign = book_side(s.switch.book, o.side).sign();
                    d.switch_legs(n, sign, o.size_mm)
                })
            })
            .collect()
    }

    fn check_switch_order(
        &self,
        n: usize,
        side: Side,
        size_mm: i64,
        except: Option<(u64, PlatformLine)>,
    ) -> Result<(), String> {
        let d = self.bonds.as_ref().expect("bonds on");
        self.check_bond_legs(&d.switch_legs(n, side.sign(), size_mm), side, except)
    }

    /// Posts the player's order on a switch; `side` is the switch's.
    pub(super) fn player_switch_post(
        &mut self,
        code: &str,
        book: BondBook,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let n = self.player_switch(code, book)?;
        self.check_switch_order(n, side, size_mm, None)?;
        let d = self.bonds.as_ref().expect("bonds on");
        let s = &d.switches.books[n];
        let on = book_side(book, side);
        let best = s.book.best_against(on.opposite(), Party::Player);
        if let Some(off) = through_the_mid(on, px, s.last_mid_bp8, best, false) {
            let what = format!(
                "{side} {code}{} at {} bp",
                book.suffix(),
                spread_px_text(px)
            );
            let mid = format!("{:.2} bp", s.last_mid_bp8 / 8.0);
            return Err(fat_finger(&what, off, &mid));
        }
        self.post_switch(Party::Player, n, on, px, size_mm)
    }

    /// Trades a switch at its best price, unless it is too far from the last mid.
    pub(super) fn player_switch_aggress(
        &mut self,
        code: &str,
        book: BondBook,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let n = self.player_switch(code, book)?;
        self.check_switch_order(n, side, size_mm, None)?;
        let d = self.bonds.as_mut().expect("bonds on");
        let s = &mut d.switches.books[n];
        let on = book_side(book, side);
        let best = s.book.best_against(on.opposite(), Party::Player);
        let best = best.ok_or_else(|| VenueError::NoLiquidity.to_string())?;
        let off = best.0 as f64 - s.last_mid_bp8;
        if off.abs() > FAT_FINGER_EIGHTHS {
            let what = format!(
                "{side} {code}{} at {} bp",
                book.suffix(),
                spread_px_text(best)
            );
            let mid = format!("{:.2} bp", s.last_mid_bp8 / 8.0);
            return Err(fat_finger(&what, (off, FAT_FINGER_EIGHTHS), &mid));
        }
        let fills = s.book.aggress(Party::Player, on, size_mm, best);
        let fills = fills.map_err(|e| e.to_string())?;
        self.record_switch_fills(n, &fills);
        Ok(())
    }

    /// The player's resting switch orders: code, book, the switch's side, the order.
    pub(super) fn player_switch_order_lines(&self) -> Vec<(String, BondBook, Side, Order)> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for s in &d.switches.books {
            let book = s.switch.book;
            for o in s.book.orders_of(Party::Player) {
                out.push((s.code.clone(), book, book_side(book, o.side), o));
            }
        }
        out
    }

    // ---------- on the platforms ----------

    /// The switches a platform of `kind` lists: the linkers' and their breakevens' on a linker
    /// platform, the nominals' on a nominals one.
    pub(super) fn switch_lines(&self, kind: PlatformKind) -> Vec<PlatformLine> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let books = d.switches.books.iter();
        books
            .filter(|s| {
                let linker = d.screens[s.legs[0].0].comparator.is_some();
                match kind {
                    PlatformKind::IlBonds => linker,
                    PlatformKind::Nominals => !linker,
                    _ => false,
                }
            })
            .map(|s| PlatformLine::Switch(s.switch))
            .collect()
    }

    /// Where a platform freezes a switch: its book's mid without the player, else its last.
    pub fn switch_platform_mid_bp8(&self, switch: BondSwitch) -> Option<f64> {
        let d = self.bonds.as_ref()?;
        Some(d.switch_mid_bp8(d.switch_of(switch)?))
    }

    /// A switch as the desk shows it: `OATEI29/36BE`.
    pub fn switch_name(&self, switch: BondSwitch) -> Option<String> {
        let d = self.bonds.as_ref()?;
        let s = &d.switches.books[d.switch_of(switch)?];
        Some(format!("{}{}", s.code, switch.book.suffix()))
    }

    /// The line of a switch typed by the player.
    pub(super) fn player_switch_line(
        &self,
        code: &str,
        book: BondBook,
    ) -> Result<PlatformLine, String> {
        let n = self.player_switch(code, book)?;
        let d = self.bonds.as_ref().expect("bonds on");
        Ok(PlatformLine::Switch(d.switches.books[n].switch))
    }

    /// Refuses the player's interest in a switch that its screen would refuse.
    pub(crate) fn check_switch_interest(
        &self,
        switch: BondSwitch,
        side: Side,
        size_mm: i64,
        platform_id: u64,
    ) -> Result<(), String> {
        let d = self.bonds.as_ref().ok_or("no bonds in this session")?;
        let n = d
            .switch_of(switch)
            .ok_or("no such switch in this session")?;
        let except = Some((platform_id, PlatformLine::Switch(switch)));
        self.check_switch_order(n, side, size_mm, except)
    }

    /// Two interests crossed on a platform in a switch at its frozen level: booked as a fill of
    /// its screen, the buyer's the switch's side.
    pub(crate) fn switch_platform_cross(&mut self, switch: BondSwitch, c: &Cross) {
        let Some(n) = self.bonds.as_ref().and_then(|d| d.switch_of(switch)) else {
            return;
        };
        let fill = Fill {
            passive_order: 0,
            passive: c.seller,
            aggressor: c.buyer,
            aggressor_side: book_side(switch.book, Side::Buy),
            px: c.px,
            size_mm: c.size_mm,
        };
        self.record_switch_fills(n, &[fill]);
    }

    /// `who`'s switches as it sees them on a platform, if it quotes the bond screens.
    pub(super) fn switch_platform_desk(&self, who: Party) -> Vec<OtherLine> {
        let Some(d) = &self.bonds else {
            return Vec::new();
        };
        let books = d.switches.books.iter().enumerate();
        books
            .map(|(n, s)| OtherLine {
                line: PlatformLine::Switch(s.switch),
                inventory_mm: d.switch_held(who, n),
                own_bp: d.switch_sheet_bp(s),
                mid_bp: s.book.mid_excluding_bp8(who).map(|m| m / 8.0),
                half_width_bp: s.width_bp / 2.0,
                in_yield: s.switch.book == BondBook::Linker,
            })
            .collect()
    }
}
