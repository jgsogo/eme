//! Recurring rule with inclusive optional effective dates.

use chrono::NaiveDate;
use serde::Serialize;

use super::{MealArrangement, MealType, MealWeekday};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecurringParticipationRule {
    pub id: i64,
    pub member_id: i64,
    pub weekday: MealWeekday,
    pub meal_type: MealType,
    pub arrangement: MealArrangement,
    pub effective_from: Option<NaiveDate>,
    pub effective_until: Option<NaiveDate>,
}
impl RecurringParticipationRule {
    pub fn applies_on(&self, date: NaiveDate) -> bool {
        self.weekday == MealWeekday::from_date(date)
            && self.effective_from.is_none_or(|from| date >= from)
            && self.effective_until.is_none_or(|until| date <= until)
    }
}
