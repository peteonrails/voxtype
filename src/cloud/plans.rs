//! Voxtype Cloud plan overview.
//!
//! Paid plans (Voxtype Cloud Pro and Voxtype Enterprise) are marked "coming
//! soon" in 2.0 until public launch and billing open. Early testers with an
//! issued license key can configure it today via `voxtype keys set
//! voxtype-cloud`, `VOXTYPE_CLOUD_LICENSE_KEY`, or `[voxtype-cloud]
//! license_key_file`.

/// Availability state for a Voxtype Cloud plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAvailability {
    Available,
    ComingSoon,
}

impl PlanAvailability {
    /// Short display label used by the CLI and TUI.
    pub const fn label(self) -> &'static str {
        match self {
            PlanAvailability::Available => "Available now",
            PlanAvailability::ComingSoon => "Coming soon",
        }
    }
}

/// One tier in the Voxtype Cloud lineup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CloudPlan {
    pub id: &'static str,
    pub name: &'static str,
    pub availability: PlanAvailability,
    pub summary: &'static str,
    pub access: &'static str,
}

/// Canonical Voxtype Cloud plans shared by the CLI, TUI, and JSON output.
pub const CLOUD_PLANS: &[CloudPlan] = &[
    CloudPlan {
        id: "free",
        name: "Free / Early Tester",
        availability: PlanAvailability::Available,
        summary: "160 min/mo (60 min/day) with no account, or an issued early-tester license key.",
        access: "Run `voxtype cloud trial`, or set a key with `voxtype keys set voxtype-cloud`.",
    },
    CloudPlan {
        id: "pro",
        name: "Voxtype Cloud Pro",
        availability: PlanAvailability::ComingSoon,
        summary: "Higher monthly limits, priority capacity, and hosted models for daily dictation and meetings.",
        access: "Coming soon. Early-tester keys work now via `voxtype keys set voxtype-cloud`.",
    },
    CloudPlan {
        id: "enterprise",
        name: "Voxtype Enterprise",
        availability: PlanAvailability::ComingSoon,
        summary: "Team key management, higher volume, and dedicated or custom endpoints.",
        access: "Coming soon. Early-tester keys work now via `voxtype keys set voxtype-cloud`.",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_plans_are_marked_coming_soon() {
        let free = CLOUD_PLANS.iter().find(|p| p.id == "free").unwrap();
        let pro = CLOUD_PLANS.iter().find(|p| p.id == "pro").unwrap();
        let enterprise = CLOUD_PLANS.iter().find(|p| p.id == "enterprise").unwrap();

        assert_eq!(free.availability, PlanAvailability::Available);
        assert_eq!(free.availability.label(), "Available now");

        assert_eq!(pro.name, "Voxtype Cloud Pro");
        assert_eq!(pro.availability, PlanAvailability::ComingSoon);
        assert_eq!(pro.availability.label(), "Coming soon");

        assert_eq!(enterprise.name, "Voxtype Enterprise");
        assert_eq!(enterprise.availability, PlanAvailability::ComingSoon);
        assert_eq!(enterprise.availability.label(), "Coming soon");
    }

    #[test]
    fn plan_copy_has_no_em_dashes() {
        for plan in CLOUD_PLANS {
            for field in [
                plan.id,
                plan.name,
                plan.availability.label(),
                plan.summary,
                plan.access,
            ] {
                assert!(!field.contains('\u{2014}'), "em dash in {field:?}");
                assert!(!field.contains('\u{2013}'), "en dash in {field:?}");
            }
        }
    }
}
