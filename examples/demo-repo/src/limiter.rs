pub struct TokenBucket {
    pub capacity: u32,
    pub remaining: u32,
}

impl TokenBucket {
    pub fn new(capacity: u32) -> Self {
        Self { capacity, remaining: capacity }
    }

    pub fn check_quota(&mut self, cost: u32) -> bool {
        if self.remaining >= cost {
            self.remaining -= cost;
            true
        } else {
            false
        }
    }
}
