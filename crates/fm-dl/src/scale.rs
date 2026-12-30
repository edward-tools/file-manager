//! 要開幾條連線。純邏輯。

use fm_core::download::{Connections, MAX_CONNECTIONS};

pub const AUTO_START: u8 = 8;
pub const AUTO_MAX: u8 = 16;
const STEP: u8 = 4;

#[derive(Debug)]
pub struct Scale {
    target: u8,
    ceiling: u8,
    /// 上一次加連線時的速度；`None` 表示還沒量過。
    best: Option<u64>,
}

impl Scale {
    pub fn new(wish: Connections) -> Scale {
        let (target, ceiling) = match wish {
            Connections::Auto => (AUTO_START, AUTO_MAX),
            Connections::Fixed(n) => {
                let n = n.clamp(1, MAX_CONNECTIONS);
                (n, n)
            }
        };
        Scale {
            target,
            ceiling,
            best: None,
        }
    }

    pub fn target(&self) -> u8 {
        self.target
    }

    /// 每段量測期間的總速度：比上次快 10% 以上才再加。
    pub fn measured(&mut self, speed: u64) {
        if self.target >= self.ceiling || speed == 0 {
            return;
        }
        let faster = self.best.is_none_or(|best| speed > best + best / 10);
        if faster {
            self.best = Some(speed);
            self.target = self.target.saturating_add(STEP).min(self.ceiling);
        }
    }

    /// 伺服器回 429／503：減半，之後不再超過。
    pub fn slow_down(&mut self) {
        self.target = (self.target / 2).max(1);
        self.ceiling = self.target;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_only_while_it_helps() {
        let mut scale = Scale::new(Connections::Auto);
        assert_eq!(scale.target(), 8);
        scale.measured(100);
        assert_eq!(scale.target(), 12);
        scale.measured(105);
        assert_eq!(scale.target(), 12);
        scale.measured(200);
        scale.measured(400);
        scale.measured(800);
        assert_eq!(scale.target(), 16);
        scale.slow_down();
        assert_eq!(scale.target(), 8);
        scale.measured(10_000);
        assert_eq!(scale.target(), 8);
    }

    #[test]
    fn fixed_is_the_ceiling() {
        let mut scale = Scale::new(Connections::Fixed(32));
        scale.measured(100);
        assert_eq!(scale.target(), 32);
        assert_eq!(Scale::new(Connections::Fixed(200)).target(), 32);
        assert_eq!(Scale::new(Connections::Fixed(0)).target(), 1);
        let mut one = Scale::new(Connections::Fixed(1));
        one.slow_down();
        assert_eq!(one.target(), 1);
    }
}
