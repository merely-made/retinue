pub const CHIP_MIN_DBM: i8 = -9;
pub const CHIP_MAX_DBM: i8 = 22;

#[derive(Clone, Copy, Debug)]
pub enum FrontEnd {
    Direct,
    PadAndPa {
        pad_db: i8,
        pa_gain_db: i8,
        bypass_loss_db: i8,
        cap_dbm: i8,
        pa_input_max_dbm: i8,
        select_pa: fn(bool),
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxPlan {
    pub chip_dbm: i8,
    pub pa: bool,
    pub antenna_dbm: i8,
}

impl FrontEnd {
    pub fn max_antenna_dbm(&self) -> i8 {
        match *self {
            Self::Direct => CHIP_MAX_DBM,
            Self::PadAndPa { cap_dbm, .. } => cap_dbm,
        }
    }

    pub fn plan(&self, antenna_dbm: i8) -> TxPlan {
        match *self {
            Self::Direct => {
                let chip_dbm = antenna_dbm.clamp(CHIP_MIN_DBM, CHIP_MAX_DBM);
                TxPlan {
                    chip_dbm,
                    pa: false,
                    antenna_dbm: chip_dbm,
                }
            }
            Self::PadAndPa {
                pad_db,
                pa_gain_db,
                bypass_loss_db,
                cap_dbm,
                pa_input_max_dbm,
                ..
            } => {
                let bypass_loss = pad_db + bypass_loss_db;
                let wanted = antenna_dbm.min(cap_dbm);
                if wanted <= CHIP_MAX_DBM - bypass_loss {
                    let chip_dbm = (wanted + bypass_loss).clamp(CHIP_MIN_DBM, CHIP_MAX_DBM);
                    TxPlan {
                        chip_dbm,
                        pa: false,
                        antenna_dbm: chip_dbm - bypass_loss,
                    }
                } else {
                    let pa_chip_max = CHIP_MAX_DBM.min(pa_input_max_dbm + pad_db);
                    let chip_dbm = (wanted + pad_db - pa_gain_db).clamp(CHIP_MIN_DBM, pa_chip_max);
                    TxPlan {
                        chip_dbm,
                        pa: true,
                        antenna_dbm: chip_dbm - pad_db + pa_gain_db,
                    }
                }
            }
        }
    }

    pub fn select(&self, pa: bool) {
        if let Self::PadAndPa { select_pa, .. } = *self {
            select_pa(pa);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: bool) {}

    fn v4() -> FrontEnd {
        FrontEnd::PadAndPa {
            pad_db: 17,
            pa_gain_db: 30,
            bypass_loss_db: 1,
            cap_dbm: 20,
            pa_input_max_dbm: 5,
            select_pa: none,
        }
    }

    #[test]
    fn low_requests_use_the_bypass() {
        assert_eq!(
            v4().plan(0),
            TxPlan {
                chip_dbm: 18,
                pa: false,
                antenna_dbm: 0
            }
        );
        assert!(!v4().plan(4).pa);
        assert_eq!(v4().plan(4).chip_dbm, 22);
        assert_eq!(v4().plan(-40).antenna_dbm, CHIP_MIN_DBM - 18);
    }

    #[test]
    fn high_requests_use_the_pa_under_the_cap() {
        assert_eq!(
            v4().plan(17),
            TxPlan {
                chip_dbm: 4,
                pa: true,
                antenna_dbm: 17
            }
        );
        assert_eq!(v4().plan(30), v4().plan(20));
        assert_eq!(v4().plan(30).antenna_dbm, 20);
    }

    #[test]
    fn no_plan_exceeds_the_cap_or_the_pa_input_rating() {
        for request in -60..=60 {
            let plan = v4().plan(request);
            assert!(plan.antenna_dbm <= 20, "{request}: {plan:?}");
            assert!((CHIP_MIN_DBM..=CHIP_MAX_DBM).contains(&plan.chip_dbm));
            if plan.pa {
                assert!(plan.chip_dbm - 17 <= 5, "{request}: {plan:?}");
            }
        }
    }

    #[test]
    fn antenna_power_never_falls_as_the_request_rises() {
        let mut last = i8::MIN;
        for request in -60..=60 {
            let now = v4().plan(request).antenna_dbm;
            assert!(now >= last, "{request}: {now} < {last}");
            last = now;
        }
    }

    #[test]
    fn a_direct_chain_is_the_chip() {
        assert_eq!(FrontEnd::Direct.plan(17).chip_dbm, 17);
        assert_eq!(FrontEnd::Direct.plan(30).antenna_dbm, CHIP_MAX_DBM);
        assert_eq!(FrontEnd::Direct.max_antenna_dbm(), CHIP_MAX_DBM);
    }
}
