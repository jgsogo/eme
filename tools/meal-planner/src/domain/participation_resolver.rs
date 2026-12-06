//! Stateless resolver independent of persistence, HTTP, and agent runtime.

use chrono::NaiveDate;

use super::{
    FamilyMember, MealException, MealParticipation, RecurringParticipationRule, resolve_date,
    resolve_week,
};

pub struct ParticipationResolver;

impl ParticipationResolver {
    pub fn resolve_date(
        date: NaiveDate,
        members: &[FamilyMember],
        rules: &[RecurringParticipationRule],
        exceptions: &[MealException],
    ) -> Vec<MealParticipation> {
        resolve_date(date, members, rules, exceptions)
    }

    pub fn resolve_week(
        start: NaiveDate,
        members: &[FamilyMember],
        rules: &[RecurringParticipationRule],
        exceptions: &[MealException],
    ) -> Vec<MealParticipation> {
        resolve_week(start, members, rules, exceptions)
    }
}
