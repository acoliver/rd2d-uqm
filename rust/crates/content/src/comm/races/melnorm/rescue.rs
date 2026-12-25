use super::*;
use uqm_engine::math::RandomContext;
use uqm_engine::StoryKey;

fn position(s: &CSisState) -> (i16, i16) {
    // units.h, original hyperspace speed factors (not normalized).
    (
        ((s.log_x.wrapping_mul(6250).wrapping_add(49920)) / 99840) as i16,
        (9999 - (s.log_y.wrapping_mul(625).wrapping_add(6000)) / 12000) as i16,
    )
}
/// Items the Melnorme take for a rescue, counted by module number.
struct Payment {
    counts: [u8; 14],
    /// The first item drawn, or 255 if none was.
    first: u8,
    /// The highest-numbered item drawn, or 255 if none was.
    last: u8,
    total: u16,
}

impl Payment {
    fn add(&mut self, item: u8, cost: u8) {
        if self.first == 255 {
            self.first = item;
            self.last = item;
        } else if item > self.last {
            self.last = item;
        }
        self.counts[usize::from(item)] += 1;
        self.total = self.total.wrapping_add(u16::from(cost));
    }
}

/// Crew pods and storage bays beyond those the crew and cargo occupy. Negative when short.
struct Spare {
    pods: i8,
    bays: i8,
}

impl Spare {
    fn of(ship: &CSisState) -> Self {
        let mut pods = -(ship.crew_enlisted.div_ceil(50) as i8);
        let mut bays = -(ship.total_element_mass.div_ceil(500) as i8);
        for m in ship.module_slots {
            if m == 3 {
                pods = pods.wrapping_add(1);
            } else if m == 4 {
                bays = bays.wrapping_add(1);
            }
        }
        Self { pods, bays }
    }
}

/// Removes the item `random` selects and returns its module number, or `None` if it selects
/// nothing that can be taken.
fn take_item(ship: &mut CSisState, random: u32, counts: &[u8; 14], spare: &Spare) -> Option<u8> {
    let kind = (random as u8) % 4;
    match kind {
        0 => {
            if ship.num_landers == 0 {
                return None;
            }
            ship.num_landers -= 1;
            Some(kind)
        }
        1 => {
            let i = ship.drive_slots.iter().position(|&m| m < 20)?;
            ship.drive_slots[i] = 20;
            Some(kind)
        }
        2 => {
            let i = ship.jet_slots.iter().position(|&m| m < 20)?;
            ship.jet_slots[i] = 21;
            Some(kind)
        }
        _ => {
            let i = usize::from(((random >> 8) as u8) % 16);
            let module = ship.module_slots[i];
            if module >= 14
                || module == 5
                || module == 6
                || (module == 4 && i16::from(counts[4]) >= i16::from(spare.bays))
                || (module == 3 && i16::from(counts[3]) >= i16::from(spare.pods))
            {
                return None;
            }
            ship.module_slots[i] = 22;
            Some(module)
        }
    }
}
impl<A: MelnormApi> Dialogue<'_, A> {
    pub(crate) fn ship_worth(&self) -> u16 {
        let s = self.api.ship();
        let mut worth = u16::from(s.num_landers) * u16::from(self.api.module_cost(0));
        for m in s.drive_slots {
            if m < 20 {
                worth = worth.wrapping_add(u16::from(self.api.module_cost(1)));
            }
        }
        for m in s.jet_slots {
            if m < 20 {
                worth = worth.wrapping_add(u16::from(self.api.module_cost(2)));
            }
        }
        let mut pods = -(s.crew_enlisted.div_ceil(50) as i8);
        for m in s.module_slots {
            if m < 14 {
                let removable = if m == 3 {
                    pods = pods.wrapping_add(1);
                    pods > 0
                } else {
                    true
                };
                if removable {
                    worth = worth.wrapping_add(u16::from(self.api.module_cost(usize::from(m))));
                }
            }
        }
        worth
    }
    fn strip_seed(&self) -> u32 {
        let s = self.api.ship();
        let (x, y) = position(&s);
        (i32::from(y) / 100) as u32 * 1013
            + (i32::from(x) / 100) as u32
            + u32::from(s.num_landers)
            + [1, 4, 7, 10]
                .into_iter()
                .map(|i| u32::from(s.module_slots[i]))
                .sum::<u32>()
    }
    /// Settles or prices a rescue: 0 takes the agreed payment, `u16::MAX` takes everything
    /// removable, and any other amount is fuel to offer. Returns whether there is a price to accept.
    pub(crate) fn strip_ship(&mut self, fuel: u16) -> bool {
        self.api.set(StoryKey::MELNORME_RESCUE_REFUSED, 0);
        match fuel {
            0 => {
                self.api.set_ship(self.session.sis_copy);
                self.api
                    .gauges(0x7fff, self.session.rescue_fuel as i16, 0x7fff);
                true
            }
            u16::MAX => {
                self.strip_everything();
                true
            }
            _ => self.offer_fuel(fuel),
        }
    }
    fn strip_everything(&mut self) {
        let mut ship = self.api.ship();
        let mut pods = -(ship.crew_enlisted.div_ceil(50) as i8);
        ship.num_landers = 0;
        ship.drive_slots = [20; 11];
        ship.jet_slots = [21; 8];
        ship.fuel_on_board = ship.fuel_on_board.min(1000);
        ship.total_bio_mass = 0;
        ship.total_element_mass = 0;
        ship.element_amounts = [0; 8];
        for m in &mut ship.module_slots {
            if *m < 14 {
                let removable = if *m == 3 {
                    pods = pods.wrapping_add(1);
                    pods > 0
                } else {
                    true
                };
                if removable {
                    *m = 22;
                }
            }
        }
        self.api.set_ship(ship);
        self.api.gauges(0x7fff, 0x7fff, 0x7fff);
    }
    fn offer_fuel(&mut self, mut fuel: u16) -> bool {
        let capacity = self.capacity();
        if u32::from(fuel) > capacity {
            fuel = capacity as u16;
        }
        let payment = self.choose_payment(fuel / 100);
        if payment.total == 0 {
            self.api.npc(i32::from(CHARITY));
            self.api.gauges(0, fuel as i16, 0);
            return false;
        }
        self.api.npc(i32::from(RESCUE_OFFER));
        self.session.rescue_fuel = fuel;
        self.api.npc(i32::from(if u32::from(fuel) == capacity {
            RESCUE_TANKS
        } else {
            RESCUE_HOME
        }));
        self.list_payment(&payment);
        true
    }
    /// Takes random items from a copy of the ship until they cover `worth`, leaving the copy in
    /// the session for when the captain accepts.
    fn choose_payment(&mut self, worth: u16) -> Payment {
        let mut rng = RandomContext::with_seed(self.strip_seed());
        let ship = self.api.ship();
        self.session.sis_copy = ship;
        let spare = Spare::of(&ship);
        let mut payment = Payment {
            counts: [0; 14],
            first: 255,
            last: 255,
            total: 0,
        };
        let mut searches = 0u8;
        while payment.total < worth && self.ship_worth() != 0 {
            searches = searches.wrapping_add(1);
            if searches == 0 {
                break;
            }
            let random = rng.next_random();
            let Some(item) = take_item(&mut self.session.sis_copy, random, &payment.counts, &spare)
            else {
                continue;
            };
            payment.add(item, self.api.module_cost(usize::from(item)));
        }
        payment
    }
    fn list_payment(&mut self, payment: &Payment) {
        for (i, &count) in payment.counts.iter().enumerate() {
            if count != 0 {
                if i == usize::from(payment.last) && i != usize::from(payment.first) {
                    self.api.npc(i32::from(END_LIST_WITH_AND));
                }
                self.api
                    .npc(i32::from(ENUMERATE_ONE + u16::from(count - 1)));
                self.api.npc(i32::from(match i {
                    0 => LANDERS,
                    1 => THRUSTERS,
                    2 => JETS,
                    3 => PODS,
                    4 => BAYS,
                    7 => DYNAMOS,
                    8 => FURNACES,
                    9 => GUNS,
                    10 => BLASTERS,
                    11 => CANNONS,
                    12 => TRACKERS,
                    13 => DEFENSES,
                    _ => panic!("unknown stripped module"),
                }));
            }
        }
    }
    pub(crate) fn do_rescue(&mut self, _r: u16) {
        let (x, y) = position(&self.api.ship());
        let dx = x.wrapping_sub(1752);
        let dy = y.wrapping_sub(1450);
        let distance = (i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)) as u32;
        let fuel = uqm_engine::math::square_root(distance).wrapping_add(200);
        if self.strip_ship(fuel) {
            self.api.response(TAKE_IT, Handler::ExitConversation, &[]);
            self.api.response(LEAVE_IT, Handler::ExitConversation, &[]);
        }
    }
}
