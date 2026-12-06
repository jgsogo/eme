//! One-off date-specific override.

use chrono::NaiveDate;
use serde::Serialize;

use super::{MealArrangement, MealType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MealException {
    pub id: i64,
    pub member_id: i64,
    pub date: NaiveDate,
    pub meal_type: MealType,
    pub arrangement: MealArrangement,
}
