use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TeamKey {
    #[serde(rename = "teamA")]
    TeamA,
    #[serde(rename = "teamB")]
    TeamB,
}

impl TeamKey {
    #[inline]
    pub fn opposite(self) -> Self {
        match self {
            Self::TeamA => Self::TeamB,
            Self::TeamB => Self::TeamA,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    #[serde(rename = "t")]
    T,
    #[serde(rename = "ct")]
    Ct,
}

impl Side {
    #[inline]
    pub fn opposite(self) -> Self {
        match self {
            Self::T => Self::Ct,
            Self::Ct => Self::T,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrenadeType {
    Flashbang,
    Smoke,
    Molotov,
    Incendiary,
    Hegrenade,
    Decoy,
}

impl GrenadeType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flashbang => "flashbang",
            Self::Smoke => "smoke",
            Self::Molotov => "molotov",
            Self::Incendiary => "incendiary",
            Self::Hegrenade => "hegrenade",
            Self::Decoy => "decoy",
        }
    }

    pub fn from_weapon(weapon: &str) -> Option<Self> {
        match weapon.trim().to_ascii_lowercase().as_str() {
            "smokegrenade" => Some(Self::Smoke),
            "flashbang" => Some(Self::Flashbang),
            "hegrenade" => Some(Self::Hegrenade),
            "molotov" => Some(Self::Molotov),
            "incgrenade" => Some(Self::Incendiary),
            "decoy" => Some(Self::Decoy),
            _ => None,
        }
    }

    pub fn from_projectile_class(class_name: &str) -> Option<Self> {
        match class_name.trim() {
            "CSmokeGrenadeProjectile" => Some(Self::Smoke),
            "CFlashbangProjectile" => Some(Self::Flashbang),
            "CHEGrenadeProjectile" => Some(Self::Hegrenade),
            "CMolotovProjectile" => Some(Self::Molotov),
            "CDecoyProjectile" => Some(Self::Decoy),
            _ => None,
        }
    }

    pub fn from_inventory_item(name: &str) -> Option<Self> {
        match name {
            "Smoke Grenade" => Some(Self::Smoke),
            "Flashbang" => Some(Self::Flashbang),
            "High Explosive Grenade" => Some(Self::Hegrenade),
            "Incendiary Grenade" => Some(Self::Incendiary),
            "Molotov" => Some(Self::Molotov),
            "Decoy Grenade" => Some(Self::Decoy),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EconomyType {
    Pistol,
    Eco,
    Semi,
    Force,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BombEventKind {
    PlantBegin,
    PlantAbort,
    Planted,
    DefuseBegin,
    DefuseAbort,
    Defused,
    Exploded,
    Dropped,
    PickedUp,
}
