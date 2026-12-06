//! Resolved arrangement for one member, meal, and local calendar date.

use chrono::NaiveDate;

use super::{FamilyMember, MealType, ParticipationStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MealParticipation {
    pub date: NaiveDate,
    pub meal_type: MealType,
    pub member: FamilyMember,
    pub status: ParticipationStatus,
}
