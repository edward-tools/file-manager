//! 上一頁／下一頁。每一站記住游標停在哪個項目。

use std::path::PathBuf;

use crate::api::Location;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub location: Location,
    /// 離開時游標所在項目的完整路徑，回來時選中它。
    pub cursor: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub struct History {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl History {
    const LIMIT: usize = 100;

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// 走到新位置之前記下目前這一站。
    pub fn push(&mut self, current: Visit) {
        self.back.push(current);
        if self.back.len() > Self::LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    pub fn go_back(&mut self, current: Visit) -> Option<Visit> {
        let visit = self.back.pop()?;
        self.forward.push(current);
        Some(visit)
    }

    pub fn go_forward(&mut self, current: Visit) -> Option<Visit> {
        let visit = self.forward.pop()?;
        self.back.push(current);
        Some(visit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(name: &str) -> Visit {
        Visit {
            location: Location::Folder(name.into()),
            cursor: None,
        }
    }

    #[test]
    fn back_and_forward() {
        let mut history = History::default();
        history.push(visit("a"));
        history.push(visit("b"));
        assert_eq!(history.go_back(visit("c")), Some(visit("b")));
        assert!(history.can_go_forward());
        assert_eq!(history.go_forward(visit("b")), Some(visit("c")));
        assert_eq!(history.go_back(visit("c")), Some(visit("b")));
        history.push(visit("b"));
        assert!(!history.can_go_forward());
    }
}
