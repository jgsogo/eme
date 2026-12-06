//! Pure household entities and deterministic meal participation resolution.

mod family_member;
mod meal_arrangement;
mod meal_exception;
mod meal_participation;
mod meal_type;
mod meal_weekday;
mod participation_resolver;
mod participation_source;
mod participation_status;
mod recurring_participation_rule;

use chrono::{Days, NaiveDate};

pub use family_member::FamilyMember;
pub use meal_arrangement::MealArrangement;
pub use meal_exception::MealException;
pub use meal_participation::MealParticipation;
pub use meal_type::MealType;
pub use meal_weekday::MealWeekday;
pub use participation_resolver::ParticipationResolver;
pub use participation_source::ParticipationSource;
pub use participation_status::ParticipationStatus;
pub use recurring_participation_rule::RecurringParticipationRule;

/// Resolve all active members for lunch and dinner. Exceptions win. Overlapping rules
/// use the latest effective start (unbounded first), then the greatest rule ID.
pub fn resolve_date(
    date: NaiveDate,
    members: &[FamilyMember],
    rules: &[RecurringParticipationRule],
    exceptions: &[MealException],
) -> Vec<MealParticipation> {
    let mut output = Vec::new();
    for member in members.iter().filter(|member| member.active) {
        for meal_type in MealType::ALL {
            let exception = exceptions.iter().find(|item| {
                item.member_id == member.id && item.date == date && item.meal_type == meal_type
            });
            let status = if let Some(item) = exception {
                ParticipationStatus::Configured {
                    arrangement: item.arrangement,
                    source: ParticipationSource::DateException,
                }
            } else {
                rules
                    .iter()
                    .filter(|rule| {
                        rule.member_id == member.id
                            && rule.meal_type == meal_type
                            && rule.applies_on(date)
                    })
                    .max_by_key(|rule| (rule.effective_from, rule.id))
                    .map_or(ParticipationStatus::Unconfigured, |rule| {
                        ParticipationStatus::Configured {
                            arrangement: rule.arrangement,
                            source: ParticipationSource::RecurringRule,
                        }
                    })
            };
            output.push(MealParticipation {
                date,
                meal_type,
                member: member.clone(),
                status,
            });
        }
    }
    output
}

/// Resolve seven consecutive local calendar dates beginning at start.
pub fn resolve_week(
    start: NaiveDate,
    members: &[FamilyMember],
    rules: &[RecurringParticipationRule],
    exceptions: &[MealException],
) -> Vec<MealParticipation> {
    (0..7)
        .filter_map(|offset| start.checked_add_days(Days::new(offset)))
        .flat_map(|date| resolve_date(date, members, rules, exceptions))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    fn member() -> FamilyMember {
        FamilyMember {
            id: 1,
            name: "Alex".into(),
            active: true,
        }
    }
    fn rule(
        id: i64,
        arrangement: MealArrangement,
        from: Option<&str>,
        until: Option<&str>,
    ) -> RecurringParticipationRule {
        RecurringParticipationRule {
            id,
            member_id: 1,
            weekday: MealWeekday::Monday,
            meal_type: MealType::Lunch,
            arrangement,
            effective_from: from.map(date),
            effective_until: until.map(date),
        }
    }
    #[test]
    fn only_lunch_and_dinner_are_supported() {
        assert_eq!(MealType::ALL, [MealType::Lunch, MealType::Dinner]);
        assert!(serde_json::from_str::<MealType>(r#""breakfast""#).is_err());
    }

    #[test]
    fn exception_overrides_rule_and_can_mean_not_participating() {
        let exception = MealException {
            id: 1,
            member_id: 1,
            date: date("2026-11-16"),
            meal_type: MealType::Lunch,
            arrangement: MealArrangement::NotParticipating,
        };
        let result = resolve_date(
            date("2026-11-16"),
            &[member()],
            &[rule(1, MealArrangement::School, None, None)],
            &[exception],
        );
        assert_eq!(
            result[0].status,
            ParticipationStatus::Configured {
                arrangement: MealArrangement::NotParticipating,
                source: ParticipationSource::DateException
            }
        );
    }
    #[test]
    fn latest_overlapping_rule_wins() {
        let result = resolve_date(
            date("2026-11-16"),
            &[member()],
            &[
                rule(1, MealArrangement::Home, Some("2026-01-01"), None),
                rule(2, MealArrangement::School, Some("2026-11-01"), None),
            ],
            &[],
        );
        assert_eq!(
            result[0].status,
            ParticipationStatus::Configured {
                arrangement: MealArrangement::School,
                source: ParticipationSource::RecurringRule
            }
        );
    }
    #[test]
    fn effective_boundaries_and_weekdays_are_respected() {
        let rules = [rule(
            1,
            MealArrangement::Away,
            Some("2026-11-16"),
            Some("2026-11-16"),
        )];
        assert!(matches!(
            resolve_date(date("2026-11-16"), &[member()], &rules, &[])[0].status,
            ParticipationStatus::Configured { .. }
        ));
        assert_eq!(
            resolve_date(date("2026-11-17"), &[member()], &rules, &[])[0].status,
            ParticipationStatus::Unconfigured
        );
    }
    #[test]
    fn missing_configuration_is_distinct_and_week_has_seven_days() {
        assert!(
            resolve_date(date("2026-11-16"), &[member()], &[], &[])
                .iter()
                .all(|item| item.status == ParticipationStatus::Unconfigured)
        );
        assert_eq!(
            resolve_week(date("2026-11-16"), &[member()], &[], &[]).len(),
            14
        );
    }
}
