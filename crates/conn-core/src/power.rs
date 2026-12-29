//! A Windows power plan.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
}
