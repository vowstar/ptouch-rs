// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Shared monochrome P-Touch vector icon (SVG) and Unicode symbol catalog.
//!
//! Embedded SVGs are stored directly in layouts.

/// Symbol & icon filter categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SymbolCategory {
    #[default]
    All,
    Electrical,
    SafetyWarning,
    ProhibitedSignage,
    ElectronicsIt,
    Arrows,
    Math,
    Greek,
    SuperSub,
    Currency,
    MarksTools,
}

impl SymbolCategory {
    pub const ALL: [Self; 11] = [
        Self::All,
        Self::Electrical,
        Self::SafetyWarning,
        Self::ProhibitedSignage,
        Self::ElectronicsIt,
        Self::Arrows,
        Self::Math,
        Self::Greek,
        Self::SuperSub,
        Self::Currency,
        Self::MarksTools,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Electrical => "Electrical",
            Self::SafetyWarning => "Safety & Warning",
            Self::ProhibitedSignage => "Prohibited & Signs",
            Self::ElectronicsIt => "Electronics & IT",
            Self::Arrows => "Arrows",
            Self::Math => "Math",
            Self::Greek => "Greek",
            Self::SuperSub => "Super / Subscript",
            Self::Currency => "Currency",
            Self::MarksTools => "Marks & Tools",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        let lower = s.trim().to_ascii_lowercase();
        match lower.as_str() {
            "all" | "" => Some(Self::All),
            "electrical" | "elec" | "wiring" => Some(Self::Electrical),
            "safety" | "warning" | "safety_warning" | "safety & warning" => {
                Some(Self::SafetyWarning)
            }
            "prohibited" | "signs" | "signage" | "prohibited_signage" | "prohibited & signs" => {
                Some(Self::ProhibitedSignage)
            }
            "electronics" | "it" | "electronics_it" | "electronics & it" | "tech" => {
                Some(Self::ElectronicsIt)
            }
            "arrows" | "arrow" => Some(Self::Arrows),
            "math" | "mathematics" => Some(Self::Math),
            "greek" => Some(Self::Greek),
            "super" | "sub" | "supersub" | "super_sub" | "super / subscript" | "fractions" => {
                Some(Self::SuperSub)
            }
            "currency" | "money" => Some(Self::Currency),
            "tools" | "tool" | "marks" | "marks_tools" | "marks & tools" | "workshop"
            | "toolbox" => Some(Self::MarksTools),
            _ => None,
        }
    }
}

/// A built-in monochrome vector icon (body placed inside a `64x64` SVG viewBox).
pub struct VectorIcon {
    pub id: &'static str,
    pub name: &'static str,
    pub category: SymbolCategory,
    pub keywords: &'static str,
    /// Inner SVG elements rendered on a `0 0 64 64` canvas in solid black.
    pub svg_body: &'static str,
}

impl VectorIcon {
    /// Complete standalone SVG document suitable for `ptouch-render`'s SVG loader.
    pub fn to_svg(&self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\" width=\"64\" height=\"64\">{}</svg>",
            self.svg_body
        )
    }
}

/// A Unicode glyph entry with human-readable name and search keywords.
pub struct UnicodeSymbol {
    pub glyph: &'static str,
    pub name: &'static str,
    pub category: SymbolCategory,
    pub keywords: &'static str,
}

/// Look up a built-in vector icon by its exact `id` (case-insensitive).
pub fn find_icon(id: &str) -> Option<&'static VectorIcon> {
    let needle = id.trim();
    VECTOR_ICONS
        .iter()
        .find(|icon| icon.id.eq_ignore_ascii_case(needle))
}

/// Search built-in vector icons by optional keyword query and category.
pub fn search_icons(query: &str, category: SymbolCategory) -> Vec<&'static VectorIcon> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    VECTOR_ICONS
        .iter()
        .filter(|icon| {
            if category != SymbolCategory::All && icon.category != category {
                return false;
            }
            if tokens.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {}",
                icon.id.to_ascii_lowercase(),
                icon.name.to_ascii_lowercase(),
                icon.keywords.to_ascii_lowercase()
            );
            tokens.iter().all(|tok| hay.contains(tok.as_str()))
        })
        .collect()
}

/// All built-in monochrome P-Touch style vector icons.
pub const VECTOR_ICONS: &[VectorIcon] = &[
    // ==================== Electrical & Wiring Diagrams ====================
    VectorIcon {
        id: "elec_earth_ground",
        name: "Earth Ground",
        category: SymbolCategory::Electrical,
        keywords: "gnd earth ground electrical wiring schematic",
        svg_body: r##"<path d="M32 8V34M12 34H52M19 44H45M26 54H38" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_protective_earth",
        name: "Protective Earth",
        category: SymbolCategory::Electrical,
        keywords: "pe protective earth ground safety electrical",
        svg_body: r##"<circle cx="32" cy="32" r="27" fill="none" stroke="#000" stroke-width="4.5"/><path d="M32 13V34M16 34H48M22 42H42M27 50H37" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_chassis_ground",
        name: "Chassis Ground",
        category: SymbolCategory::Electrical,
        keywords: "chassis frame ground electrical schematic",
        svg_body: r##"<path d="M32 10V34M14 34H50M14 34L8 52M32 34L26 52M50 34L44 52" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "elec_ac_wave",
        name: "AC Sine Wave",
        category: SymbolCategory::Electrical,
        keywords: "ac alternating current sine wave power voltage",
        svg_body: r##"<path d="M8 34C15 14 25 14 32 32C39 50 49 50 56 30" fill="none" stroke="#000" stroke-width="5.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_dc_power",
        name: "DC Current",
        category: SymbolCategory::Electrical,
        keywords: "dc direct current power voltage solid dashed",
        svg_body: r##"<path d="M8 22H56M8 42H20M26 42H38M44 42H56" fill="none" stroke="#000" stroke-width="5.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_fuse",
        name: "Fuse",
        category: SymbolCategory::Electrical,
        keywords: "fuse overcurrent protection schematic electrical",
        svg_body: r##"<path d="M4 32H60" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/><rect x="16" y="20" width="32" height="24" rx="2" fill="none" stroke="#000" stroke-width="4.5"/>"##,
    },
    VectorIcon {
        id: "elec_breaker",
        name: "Circuit Breaker",
        category: SymbolCategory::Electrical,
        keywords: "breaker mcb switch panel disconnect electrical",
        svg_body: r##"<path d="M4 38H18L44 18M46 38H60" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/><circle cx="18" cy="38" r="4" fill="#000"/><circle cx="46" cy="38" r="4" fill="#000"/><path d="M22 22Q32 10 42 22" fill="none" stroke="#000" stroke-width="3.5" stroke-dasharray="4 4"/>"##,
    },
    VectorIcon {
        id: "elec_switch",
        name: "Switch (SPST)",
        category: SymbolCategory::Electrical,
        keywords: "switch spst toggle contact wiring schematic",
        svg_body: r##"<path d="M4 38H18L44 20M46 38H60" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/><circle cx="18" cy="38" r="4.5" fill="#000"/><circle cx="46" cy="38" r="4.5" fill="none" stroke="#000" stroke-width="3.5"/>"##,
    },
    VectorIcon {
        id: "elec_resistor",
        name: "Resistor",
        category: SymbolCategory::Electrical,
        keywords: "resistor ohm impedance schematic electronics",
        svg_body: r##"<path d="M4 32H14L18 18L25 46L32 18L39 46L46 18L50 32H60" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "elec_capacitor",
        name: "Capacitor",
        category: SymbolCategory::Electrical,
        keywords: "capacitor farad cap schematic electronics",
        svg_body: r##"<path d="M4 32H26M38 32H60M26 12V52M38 12V52" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_inductor",
        name: "Inductor / Coil",
        category: SymbolCategory::Electrical,
        keywords: "inductor coil choke henry schematic electronics",
        svg_body: r##"<path d="M4 38H12C12 20 22 20 22 38C22 20 32 20 32 38C32 20 42 20 42 38C42 20 52 20 52 38H60" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "elec_diode",
        name: "Diode",
        category: SymbolCategory::Electrical,
        keywords: "diode rectifier polarity anode cathode schematic",
        svg_body: r##"<path d="M4 32H20M44 32H60M44 14V50" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/><polygon points="20,14 44,32 20,50" fill="#000"/>"##,
    },
    VectorIcon {
        id: "elec_led",
        name: "LED",
        category: SymbolCategory::Electrical,
        keywords: "led light emitting diode indicator electronics",
        svg_body: r##"<path d="M4 38H18M42 38H60M42 22V54" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/><polygon points="18,22 42,38 18,54" fill="#000"/><path d="M32 18L44 6M44 6H36M44 6V14M44 22L56 10M56 10H48M56 10V18" fill="none" stroke="#000" stroke-width="3.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_battery",
        name: "Battery / Cell",
        category: SymbolCategory::Electrical,
        keywords: "battery cell dc power plus minus electrical",
        svg_body: r##"<path d="M4 32H22M42 32H60M22 12V52M30 22V42M36 12V52M42 22V42" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/><path d="M10 18H18M14 14V22M48 18H56" fill="none" stroke="#000" stroke-width="3.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_motor",
        name: "Motor (M)",
        category: SymbolCategory::Electrical,
        keywords: "motor drive fan pump electrical schematic",
        svg_body: r##"<circle cx="32" cy="32" r="24" fill="none" stroke="#000" stroke-width="4.5"/><path d="M20 44V20L32 34L44 20V44" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "elec_lamp",
        name: "Lamp / Light",
        category: SymbolCategory::Electrical,
        keywords: "lamp bulb light indicator electrical",
        svg_body: r##"<circle cx="32" cy="32" r="22" fill="none" stroke="#000" stroke-width="4.5"/><path d="M17 17L47 47M47 17L17 47M4 32H10M54 32H60" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_transformer",
        name: "Transformer",
        category: SymbolCategory::Electrical,
        keywords: "transformer isolation coil ac voltage electrical",
        svg_body: r##"<path d="M6 16H14C22 16 22 26 14 26C22 26 22 36 14 36C22 36 22 46 14 46H6M58 16H50C42 16 42 26 50 26C42 26 42 36 50 36C42 36 42 46 50 46H58M29 12V52M35 12V52" fill="none" stroke="#000" stroke-width="4" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "elec_bolt",
        name: "Power Bolt",
        category: SymbolCategory::Electrical,
        keywords: "lightning bolt electricity high voltage shock power",
        svg_body: r##"<polygon points="37,4 13,36 30,36 25,60 51,26 34,26" fill="#000"/>"##,
    },
    // ==================== Safety & Warning Signage (ISO 7010) ====================
    VectorIcon {
        id: "warn_caution",
        name: "Caution",
        category: SymbolCategory::SafetyWarning,
        keywords: "warning caution alert danger exclamation triangle safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="5" stroke-linejoin="round"/><path d="M32 23V40" stroke="#000" stroke-width="5.5" stroke-linecap="round"/><circle cx="32" cy="48.5" r="3.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "warn_high_voltage",
        name: "High Voltage",
        category: SymbolCategory::SafetyWarning,
        keywords: "high voltage shock electricity danger warning triangle safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><polygon points="34,19 22,37 31,37 28,51 42,32 33,32" fill="#000"/>"##,
    },
    VectorIcon {
        id: "warn_laser",
        name: "Laser Hazard",
        category: SymbolCategory::SafetyWarning,
        keywords: "laser beam optical hazard warning triangle safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><circle cx="30" cy="41" r="4" fill="#000"/><path d="M30 41H50M30 29V52M19 41H41M22 33L38 49M38 33L22 49" stroke="#000" stroke-width="3" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "warn_hot_surface",
        name: "Hot Surface",
        category: SymbolCategory::SafetyWarning,
        keywords: "hot surface burn heat thermal warning triangle safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><path d="M18 48H46M24 43C21 38 27 33 24 27M32 43C29 38 35 33 32 27M40 43C37 38 43 33 40 27" fill="none" stroke="#000" stroke-width="3.2" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "warn_flammable",
        name: "Flammable",
        category: SymbolCategory::SafetyWarning,
        keywords: "flammable fire flame combustible warning triangle safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><path d="M32 22C36 30 43 33 41 44C40 49 36 51 32 51C27 51 23 48 23 42C23 36 28 32 28 28C30 30 31 32 31 34C33 30 31 25 32 22Z" fill="#000"/>"##,
    },
    VectorIcon {
        id: "warn_radiation",
        name: "Radiation Hazard",
        category: SymbolCategory::SafetyWarning,
        keywords: "radiation nuclear ionizing trefoil warning safety",
        svg_body: r##"<circle cx="32" cy="32" r="5" fill="#000"/><path d="M32 32L21 12A23 23 0 0 1 43 12Z" fill="#000"/><path d="M32 32L55 32A23 23 0 0 1 43 52Z" fill="#000"/><path d="M32 32L21 52A23 23 0 0 1 9 32Z" fill="#000"/><circle cx="32" cy="32" r="8" fill="none" stroke="#fff" stroke-width="2.5"/>"##,
    },
    VectorIcon {
        id: "warn_biohazard",
        name: "Biohazard",
        category: SymbolCategory::SafetyWarning,
        keywords: "biohazard biological lab medical warning safety",
        svg_body: r##"<circle cx="32" cy="21" r="12" fill="none" stroke="#000" stroke-width="5"/><circle cx="22" cy="39" r="12" fill="none" stroke="#000" stroke-width="5"/><circle cx="42" cy="39" r="12" fill="none" stroke="#000" stroke-width="5"/><circle cx="32" cy="33" r="4.5" fill="#fff" stroke="#000" stroke-width="2.5"/>"##,
    },
    VectorIcon {
        id: "warn_pinch",
        name: "Pinch / Crush Hazard",
        category: SymbolCategory::SafetyWarning,
        keywords: "pinch crush hand machinery moving parts warning safety",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><path d="M20 35H30V49H20ZM34 35H44V49H34Z" fill="#000"/><path d="M16 42H20M44 42H48M32 24V34M28 30L32 34L36 30" fill="none" stroke="#000" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "warn_toxic",
        name: "Toxic / Poison",
        category: SymbolCategory::SafetyWarning,
        keywords: "toxic poison skull chemical hazard warning safety",
        svg_body: r##"<circle cx="32" cy="24" r="14" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="26" cy="23" r="3" fill="#000"/><circle cx="38" cy="23" r="3" fill="#000"/><path d="M27 33H37M14 44L50 56M50 44L14 56" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "warn_eye_ppe",
        name: "Eye PPE",
        category: SymbolCategory::SafetyWarning,
        keywords: "eye glasses goggles ppe safety protection mandatory",
        svg_body: r##"<circle cx="32" cy="32" r="27" fill="none" stroke="#000" stroke-width="4"/><rect x="12" y="25" width="16" height="14" rx="4" fill="none" stroke="#000" stroke-width="4"/><rect x="36" y="25" width="16" height="14" rx="4" fill="none" stroke="#000" stroke-width="4"/><path d="M28 31H36" stroke="#000" stroke-width="4"/>"##,
    },
    VectorIcon {
        id: "warn_ear_ppe",
        name: "Hearing PPE",
        category: SymbolCategory::SafetyWarning,
        keywords: "ear hearing noise muffs ppe safety protection mandatory",
        svg_body: r##"<circle cx="32" cy="32" r="27" fill="none" stroke="#000" stroke-width="4"/><path d="M16 36V30A16 16 0 0 1 48 30V36" fill="none" stroke="#000" stroke-width="4.5"/><rect x="11" y="33" width="9" height="14" rx="4" fill="#000"/><rect x="44" y="33" width="9" height="14" rx="4" fill="#000"/>"##,
    },
    VectorIcon {
        id: "warn_esd",
        name: "ESD Static Sensitive",
        category: SymbolCategory::SafetyWarning,
        keywords: "esd static electricity sensitive electronics warning",
        svg_body: r##"<polygon points="32,6 60,56 4,56" fill="none" stroke="#000" stroke-width="4.5" stroke-linejoin="round"/><path d="M22 48L44 28M26 30L30 40L36 37L39 48" fill="none" stroke="#000" stroke-width="3.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    // ==================== Prohibited & General Signage ====================
    VectorIcon {
        id: "prohib_general",
        name: "Prohibited / No",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "prohibited no ban forbidden stop circle slash sign",
        svg_body: r##"<circle cx="32" cy="32" r="25" fill="none" stroke="#000" stroke-width="6"/><path d="M14 14L50 50" stroke="#000" stroke-width="6"/>"##,
    },
    VectorIcon {
        id: "prohib_no_smoking",
        name: "No Smoking",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "no smoking cigarette prohibited forbidden sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="none" stroke="#000" stroke-width="5"/><rect x="15" y="34" width="26" height="7" fill="#000"/><rect x="44" y="34" width="5" height="7" fill="#000"/><path d="M46 29C46 24 41 24 41 19M14 14L50 50" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "prohib_no_entry",
        name: "No Entry",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "no entry stop do not enter restricted prohibited sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="#000"/><rect x="13" y="26" width="38" height="12" rx="2" fill="#fff"/>"##,
    },
    VectorIcon {
        id: "prohib_do_not_touch",
        name: "Do Not Touch",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "do not touch hand prohibited forbidden sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="none" stroke="#000" stroke-width="5"/><path d="M24 38V22M30 36V19M36 36V20M42 38V25M24 38C24 46 42 46 42 38" fill="none" stroke="#000" stroke-width="4" stroke-linecap="round"/><path d="M14 14L50 50" stroke="#000" stroke-width="5"/>"##,
    },
    VectorIcon {
        id: "prohib_no_phones",
        name: "No Mobile Phones",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "no phone mobile cell prohibited forbidden sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="none" stroke="#000" stroke-width="5"/><rect x="23" y="15" width="18" height="34" rx="3" fill="none" stroke="#000" stroke-width="4"/><circle cx="32" cy="43" r="2" fill="#000"/><path d="M14 14L50 50" stroke="#000" stroke-width="5"/>"##,
    },
    VectorIcon {
        id: "prohib_no_water",
        name: "Keep Dry / No Water",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "no water keep dry waterproof moisture prohibited sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="none" stroke="#000" stroke-width="5"/><path d="M32 15C38 25 43 32 43 38A11 11 0 0 1 21 38C21 32 26 25 32 15Z" fill="#000"/><path d="M14 14L50 50" stroke="#000" stroke-width="5"/>"##,
    },
    VectorIcon {
        id: "prohib_no_trash",
        name: "No Trash",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "weee trash bin recycle electronics dispose prohibited sign",
        svg_body: r##"<path d="M18 18H46L43 52H21ZM14 18H50M26 12H38M10 14L54 54M54 14L10 54" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "sign_recycle",
        name: "Recycle",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "recycle eco green arrows environment sign",
        svg_body: r##"<path d="M32 10L44 28M44 28L36 27M44 28L45 20M52 46H26M26 46L32 40M26 46L32 52M12 46L22 28M22 28L14 30M22 28L24 36" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "sign_first_aid",
        name: "First Aid / Medical",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "first aid medical cross emergency safety sign",
        svg_body: r##"<rect x="6" y="6" width="52" height="52" rx="8" fill="none" stroke="#000" stroke-width="4.5"/><path d="M32 16V48M16 32H48" stroke="#000" stroke-width="10"/>"##,
    },
    VectorIcon {
        id: "sign_info",
        name: "Information (i)",
        category: SymbolCategory::ProhibitedSignage,
        keywords: "info information help notice sign",
        svg_body: r##"<circle cx="32" cy="32" r="26" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="32" cy="20" r="4" fill="#000"/><path d="M32 29V47M26 47H38" fill="none" stroke="#000" stroke-width="5.5" stroke-linecap="round"/>"##,
    },
    // ==================== Personal Electronics, IT, Networking & AV ====================
    VectorIcon {
        id: "it_ethernet",
        name: "Ethernet / Network",
        category: SymbolCategory::ElectronicsIt,
        keywords: "ethernet lan network rj45 cable patch panel it",
        svg_body: r##"<rect x="24" y="8" width="16" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><rect x="8" y="42" width="16" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><rect x="40" y="42" width="16" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><path d="M32 22V32M16 42V32H48V42" fill="none" stroke="#000" stroke-width="4"/>"##,
    },
    VectorIcon {
        id: "it_wifi",
        name: "Wi-Fi Wireless",
        category: SymbolCategory::ElectronicsIt,
        keywords: "wifi wireless wlan signal router internet electronics",
        svg_body: r##"<path d="M8 24A34 34 0 0 1 56 24M16 34A23 23 0 0 1 48 34M24 44A12 12 0 0 1 40 44" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/><circle cx="32" cy="53" r="4.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_bluetooth",
        name: "Bluetooth",
        category: SymbolCategory::ElectronicsIt,
        keywords: "bluetooth bt wireless pairing electronics",
        svg_body: r##"<path d="M18 20L46 44L32 56V8L46 20L18 44" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "it_usb",
        name: "USB Port",
        category: SymbolCategory::ElectronicsIt,
        keywords: "usb cable port data charger electronics",
        svg_body: r##"<path d="M32 54V12M32 10L25 20H39ZM32 42L18 32V24M32 36L46 26V20" fill="none" stroke="#000" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="54" r="5" fill="#000"/><circle cx="18" cy="21" r="4" fill="#000"/><rect x="42" y="14" width="8" height="8" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_power",
        name: "Power / Standby",
        category: SymbolCategory::ElectronicsIt,
        keywords: "power standby on off button switch electronics",
        svg_body: r##"<path d="M32 8V30M20 16A22 22 0 1 0 44 16" fill="none" stroke="#000" stroke-width="6" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "it_hdmi_display",
        name: "Monitor / HDMI",
        category: SymbolCategory::ElectronicsIt,
        keywords: "monitor screen display tv hdmi video av electronics",
        svg_body: r##"<rect x="6" y="10" width="52" height="34" rx="3" fill="none" stroke="#000" stroke-width="4.5"/><path d="M32 44V54M20 54H44" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "it_speaker",
        name: "Audio / Speaker",
        category: SymbolCategory::ElectronicsIt,
        keywords: "speaker audio sound volume av electronics",
        svg_body: r##"<polygon points="8,24 20,24 34,12 34,52 20,40 8,40" fill="#000"/><path d="M42 23A12 12 0 0 1 42 41M49 16A22 22 0 0 1 49 48" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "it_mic",
        name: "Microphone",
        category: SymbolCategory::ElectronicsIt,
        keywords: "microphone mic audio voice recording av electronics",
        svg_body: r##"<rect x="23" y="8" width="18" height="28" rx="9" fill="#000"/><path d="M15 30A17 17 0 0 0 49 30M32 47V56M22 56H42" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "it_server",
        name: "Server / Rack",
        category: SymbolCategory::ElectronicsIt,
        keywords: "server rack nas homelab datacenter it",
        svg_body: r##"<rect x="8" y="8" width="48" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><rect x="8" y="25" width="48" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><rect x="8" y="42" width="48" height="14" rx="2" fill="none" stroke="#000" stroke-width="4"/><circle cx="16" cy="15" r="2.5" fill="#000"/><circle cx="16" cy="32" r="2.5" fill="#000"/><circle cx="16" cy="49" r="2.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_laptop",
        name: "Laptop / PC",
        category: SymbolCategory::ElectronicsIt,
        keywords: "laptop computer pc workstation electronics",
        svg_body: r##"<rect x="12" y="12" width="40" height="28" rx="2" fill="none" stroke="#000" stroke-width="4.5"/><path d="M4 46H60L55 52H9Z" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_phone",
        name: "Smartphone / Device",
        category: SymbolCategory::ElectronicsIt,
        keywords: "phone smartphone mobile tablet device electronics",
        svg_body: r##"<rect x="18" y="6" width="28" height="52" rx="4" fill="none" stroke="#000" stroke-width="4.5"/><path d="M27 12H37" stroke="#000" stroke-width="3.5" stroke-linecap="round"/><circle cx="32" cy="51" r="2.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_camera",
        name: "Camera / CCTV",
        category: SymbolCategory::ElectronicsIt,
        keywords: "camera cctv security video photo electronics",
        svg_body: r##"<rect x="6" y="18" width="52" height="34" rx="4" fill="none" stroke="#000" stroke-width="4.5"/><path d="M20 18L25 11H39L44 18" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="32" cy="35" r="9" fill="none" stroke="#000" stroke-width="4.5"/>"##,
    },
    VectorIcon {
        id: "it_printer",
        name: "Printer",
        category: SymbolCategory::ElectronicsIt,
        keywords: "printer label office device electronics",
        svg_body: r##"<rect x="8" y="22" width="48" height="22" rx="3" fill="none" stroke="#000" stroke-width="4.5"/><path d="M18 22V10H46V22M18 44V54H46V44" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="48" cy="30" r="2.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "it_lock",
        name: "Padlock / Security",
        category: SymbolCategory::ElectronicsIt,
        keywords: "lock padlock security private password safe",
        svg_body: r##"<rect x="12" y="28" width="40" height="28" rx="4" fill="none" stroke="#000" stroke-width="4.5"/><path d="M20 28V20A12 12 0 0 1 44 20V28" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="32" cy="40" r="3.5" fill="#000"/><path d="M32 43V49" stroke="#000" stroke-width="4" stroke-linecap="round"/>"##,
    },
    // ==================== Workshop, Toolbox & Hand Tools ====================
    VectorIcon {
        id: "tool_wrench",
        name: "Wrench / Spanner",
        category: SymbolCategory::MarksTools,
        keywords: "wrench spanner combination metric sae tool toolbox drawer",
        svg_body: r##"<path d="M44 10A13 13 0 0 0 28 26L11 43A5 5 0 0 0 18 50L35 33A13 13 0 0 0 52 18L44 24L38 18Z" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_screwdriver",
        name: "Screwdriver",
        category: SymbolCategory::MarksTools,
        keywords: "screwdriver flathead phillips driver bit tool toolbox drawer",
        svg_body: r##"<rect x="8" y="25" width="22" height="14" rx="5" fill="#000"/><path d="M30 32H51L57 28V36L51 32" fill="#000" stroke="#000" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_pliers",
        name: "Pliers",
        category: SymbolCategory::MarksTools,
        keywords: "pliers cutters needle nose channel lock grip tool toolbox drawer",
        svg_body: r##"<path d="M12 54C16 40 24 32 32 30C40 32 48 40 52 54M24 28L28 8L32 24L36 8L40 28" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="30" r="4.5" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_hammer",
        name: "Hammer / Mallet",
        category: SymbolCategory::MarksTools,
        keywords: "hammer mallet claw sledge striking tool toolbox drawer",
        svg_body: r##"<path d="M14 14H44C49 14 53 18 54 24L45 22H36V28H24V22H14Z" fill="#000"/><rect x="26" y="27" width="8" height="31" rx="3" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_hex_key",
        name: "Hex / Allen Key",
        category: SymbolCategory::MarksTools,
        keywords: "hex allen key torx l-key metric sae tool toolbox drawer",
        svg_body: r##"<path d="M18 54V16C18 12 20 10 24 10H50" fill="none" stroke="#000" stroke-width="8" stroke-linecap="square" stroke-linejoin="round"/><path d="M32 54V26C32 23 34 21 37 21H52" fill="none" stroke="#000" stroke-width="5.5" stroke-linecap="square" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "tool_socket",
        name: "Socket",
        category: SymbolCategory::MarksTools,
        keywords: "socket drive deep shallow 1/4 3/8 1/2 impact tool toolbox drawer",
        svg_body: r##"<rect x="18" y="8" width="28" height="48" rx="4" fill="none" stroke="#000" stroke-width="4.5"/><path d="M18 22H46M18 42H46M26 22V42M38 22V42" stroke="#000" stroke-width="3.5"/><polygon points="32,11 39,15 39,19 32,20 25,19 25,15" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_ratchet",
        name: "Ratchet / Socket Wrench",
        category: SymbolCategory::MarksTools,
        keywords: "ratchet wrench socket drive breaker bar tool toolbox drawer",
        svg_body: r##"<circle cx="48" cy="20" r="11" fill="#000"/><circle cx="48" cy="20" r="4.5" fill="#fff"/><path d="M40 28L12 52" stroke="#000" stroke-width="8" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_drill",
        name: "Drill / Driver",
        category: SymbolCategory::MarksTools,
        keywords: "drill impact driver bit power tool cordless toolbox drawer",
        svg_body: r##"<path d="M12 16H40V32H28L24 52H14L18 32H12Z" fill="#000"/><rect x="40" y="19" width="8" height="10" fill="#000"/><path d="M48 24H58" stroke="#000" stroke-width="4" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_bolt_nut",
        name: "Bolt & Hex Nut",
        category: SymbolCategory::MarksTools,
        keywords: "bolt nut washer fastener hardware metric sae m3 m4 m5 toolbox drawer",
        svg_body: r##"<polygon points="32,6 52,18 52,42 32,54 12,42 12,18" fill="none" stroke="#000" stroke-width="5" stroke-linejoin="round"/><circle cx="32" cy="30" r="10" fill="none" stroke="#000" stroke-width="5"/>"##,
    },
    VectorIcon {
        id: "tool_screw",
        name: "Screw / Fastener",
        category: SymbolCategory::MarksTools,
        keywords: "screw bolt thread fastener wood machine hardware toolbox drawer",
        svg_body: r##"<path d="M16 12H48L38 22H26Z" fill="#000"/><path d="M27 22V50L32 58L37 50V22" fill="none" stroke="#000" stroke-width="4" stroke-linejoin="round"/><path d="M24 29L40 26M24 37L40 34M24 45L40 42" stroke="#000" stroke-width="3.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_tape_measure",
        name: "Tape Measure / Ruler",
        category: SymbolCategory::MarksTools,
        keywords: "tape measure ruler layout scale measuring tool toolbox drawer",
        svg_body: r##"<rect x="6" y="20" width="52" height="24" rx="3" fill="none" stroke="#000" stroke-width="4.5"/><path d="M16 20V32M24 20V28M32 20V34M40 20V28M48 20V32" stroke="#000" stroke-width="3.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_caliper",
        name: "Caliper / Precision",
        category: SymbolCategory::MarksTools,
        keywords: "caliper micrometer vernier precision gauge measuring tool toolbox drawer",
        svg_body: r##"<path d="M10 10V54L18 46V32H56V24H30V10H24V24H18V10Z" fill="#000"/><path d="M30 32V46L38 38V32Z" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_soldering_iron",
        name: "Soldering Iron",
        category: SymbolCategory::MarksTools,
        keywords: "solder soldering iron electronics flux rework station tool toolbox drawer",
        svg_body: r##"<path d="M10 54L18 46" stroke="#000" stroke-width="3.5" stroke-linecap="round"/><path d="M18 46L34 30" stroke="#000" stroke-width="9" stroke-linecap="round"/><path d="M34 30L49 15" stroke="#000" stroke-width="4.5" stroke-linecap="round"/><polygon points="48,16 58,6 52,20" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_multimeter",
        name: "Multimeter / Tester",
        category: SymbolCategory::MarksTools,
        keywords: "multimeter meter dmm voltmeter probe tester electrical tool toolbox drawer",
        svg_body: r##"<rect x="14" y="6" width="36" height="52" rx="4" fill="none" stroke="#000" stroke-width="4.5"/><rect x="21" y="13" width="22" height="12" fill="#000"/><circle cx="32" cy="39" r="9" fill="none" stroke="#000" stroke-width="3.5"/><path d="M32 39L38 33" stroke="#000" stroke-width="3.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_utility_knife",
        name: "Utility Knife / Blades",
        category: SymbolCategory::MarksTools,
        keywords: "knife blade razor utility exacto box cutter tool toolbox drawer",
        svg_body: r##"<path d="M8 46L34 20L44 30L18 56Z" fill="#000"/><polygon points="38,24 56,12 52,28 42,30" fill="none" stroke="#000" stroke-width="4" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "tool_clamp",
        name: "C-Clamp / Vise",
        category: SymbolCategory::MarksTools,
        keywords: "clamp vise grip c-clamp woodworking metalworking tool toolbox drawer",
        svg_body: r##"<path d="M44 12H24A16 16 0 0 0 24 44H44" fill="none" stroke="#000" stroke-width="7" stroke-linecap="round"/><path d="M44 12V24M44 34V56M36 52H52" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_wire_stripper",
        name: "Wire Stripper / Crimper",
        category: SymbolCategory::MarksTools,
        keywords: "wire stripper crimper terminal cable electrical tool toolbox drawer",
        svg_body: r##"<path d="M16 54L28 32L20 10L32 22L44 10L36 32L48 54" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="32" r="4" fill="#000"/>"##,
    },
    VectorIcon {
        id: "tool_tape_roll",
        name: "Tape / Adhesives",
        category: SymbolCategory::MarksTools,
        keywords: "tape adhesive glue duct electrical kapton masking toolbox drawer",
        svg_body: r##"<circle cx="28" cy="34" r="20" fill="none" stroke="#000" stroke-width="5"/><circle cx="28" cy="34" r="8" fill="none" stroke="#000" stroke-width="4.5"/><path d="M28 54H58V44H44" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "tool_key",
        name: "Key",
        category: SymbolCategory::MarksTools,
        keywords: "key access door cabinet locker hardware",
        svg_body: r##"<circle cx="20" cy="32" r="12" fill="none" stroke="#000" stroke-width="5"/><path d="M32 32H58M46 32V42M54 32V40" fill="none" stroke="#000" stroke-width="5" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_home",
        name: "Home / House",
        category: SymbolCategory::MarksTools,
        keywords: "home house building address room",
        svg_body: r##"<path d="M8 32L32 10L56 32M15 27V54H49V27M27 54V38H37V54" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "tool_clock",
        name: "Clock / Timer",
        category: SymbolCategory::MarksTools,
        keywords: "clock time timer schedule watch",
        svg_body: r##"<circle cx="32" cy="32" r="25" fill="none" stroke="#000" stroke-width="4.5"/><path d="M32 16V33L43 40" fill="none" stroke="#000" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    },
    VectorIcon {
        id: "tool_temp",
        name: "Thermometer / Temp",
        category: SymbolCategory::MarksTools,
        keywords: "thermometer temperature heat cold hvac sensor",
        svg_body: r##"<path d="M26 37V14A6 6 0 0 1 38 14V37A11 11 0 1 1 26 37Z" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="32" cy="46" r="5" fill="#000"/><path d="M32 24V44" stroke="#000" stroke-width="4" stroke-linecap="round"/>"##,
    },
    VectorIcon {
        id: "tool_scissors",
        name: "Scissors / Cut Here",
        category: SymbolCategory::MarksTools,
        keywords: "scissors cut trim tape tool toolbox drawer",
        svg_body: r##"<circle cx="16" cy="18" r="8" fill="none" stroke="#000" stroke-width="4.5"/><circle cx="16" cy="46" r="8" fill="none" stroke="#000" stroke-width="4.5"/><path d="M22 23L56 45M22 41L56 19" stroke="#000" stroke-width="4.5" stroke-linecap="round"/>"##,
    },
];

/// Comprehensive categorized Unicode symbols & characters.
pub const UNICODE_SYMBOLS: &[UnicodeSymbol] = &[
    // ==================== Large Arrows & Directions ====================
    UnicodeSymbol {
        glyph: "→",
        name: "Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow right east next",
    },
    UnicodeSymbol {
        glyph: "←",
        name: "Left Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow left west back",
    },
    UnicodeSymbol {
        glyph: "↑",
        name: "Up Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow up north top",
    },
    UnicodeSymbol {
        glyph: "↓",
        name: "Down Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow down south bottom",
    },
    UnicodeSymbol {
        glyph: "↔",
        name: "Left-Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow horizontal bidirectional",
    },
    UnicodeSymbol {
        glyph: "↕",
        name: "Up-Down Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow vertical bidirectional",
    },
    UnicodeSymbol {
        glyph: "↗",
        name: "Up-Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow diagonal ne",
    },
    UnicodeSymbol {
        glyph: "↘",
        name: "Down-Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow diagonal se",
    },
    UnicodeSymbol {
        glyph: "↙",
        name: "Down-Left Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow diagonal sw",
    },
    UnicodeSymbol {
        glyph: "↖",
        name: "Up-Left Arrow",
        category: SymbolCategory::Arrows,
        keywords: "arrow diagonal nw",
    },
    UnicodeSymbol {
        glyph: "⇒",
        name: "Double Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "double arrow right implies",
    },
    UnicodeSymbol {
        glyph: "⇐",
        name: "Double Left Arrow",
        category: SymbolCategory::Arrows,
        keywords: "double arrow left",
    },
    UnicodeSymbol {
        glyph: "⇑",
        name: "Double Up Arrow",
        category: SymbolCategory::Arrows,
        keywords: "double arrow up",
    },
    UnicodeSymbol {
        glyph: "⇓",
        name: "Double Down Arrow",
        category: SymbolCategory::Arrows,
        keywords: "double arrow down",
    },
    UnicodeSymbol {
        glyph: "⇔",
        name: "Double Left-Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "double arrow iff",
    },
    UnicodeSymbol {
        glyph: "➔",
        name: "Heavy Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick heavy large arrow right",
    },
    UnicodeSymbol {
        glyph: "➜",
        name: "Bold Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick bold large arrow right",
    },
    UnicodeSymbol {
        glyph: "⬅",
        name: "Black Left Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick solid large arrow left",
    },
    UnicodeSymbol {
        glyph: "➡",
        name: "Black Right Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick solid large arrow right",
    },
    UnicodeSymbol {
        glyph: "⬆",
        name: "Black Up Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick solid large arrow up",
    },
    UnicodeSymbol {
        glyph: "⬇",
        name: "Black Down Arrow",
        category: SymbolCategory::Arrows,
        keywords: "thick solid large arrow down",
    },
    UnicodeSymbol {
        glyph: "↩",
        name: "Return Left",
        category: SymbolCategory::Arrows,
        keywords: "arrow return hook left",
    },
    UnicodeSymbol {
        glyph: "↪",
        name: "Return Right",
        category: SymbolCategory::Arrows,
        keywords: "arrow return hook right",
    },
    UnicodeSymbol {
        glyph: "↻",
        name: "Clockwise Rotate",
        category: SymbolCategory::Arrows,
        keywords: "rotate clockwise refresh cycle",
    },
    UnicodeSymbol {
        glyph: "↺",
        name: "Counter-Clockwise",
        category: SymbolCategory::Arrows,
        keywords: "rotate counterclockwise undo",
    },
    UnicodeSymbol {
        glyph: "⇄",
        name: "Swap Arrows",
        category: SymbolCategory::Arrows,
        keywords: "swap exchange bidirectional",
    },
    UnicodeSymbol {
        glyph: "⇅",
        name: "Vertical Swap",
        category: SymbolCategory::Arrows,
        keywords: "swap vertical up down",
    },
    UnicodeSymbol {
        glyph: "▶",
        name: "Right Triangle",
        category: SymbolCategory::Arrows,
        keywords: "play pointer right triangle",
    },
    UnicodeSymbol {
        glyph: "◀",
        name: "Left Triangle",
        category: SymbolCategory::Arrows,
        keywords: "pointer left triangle",
    },
    UnicodeSymbol {
        glyph: "▲",
        name: "Up Triangle",
        category: SymbolCategory::Arrows,
        keywords: "pointer up triangle",
    },
    UnicodeSymbol {
        glyph: "▼",
        name: "Down Triangle",
        category: SymbolCategory::Arrows,
        keywords: "pointer down triangle",
    },
    // ==================== Mathematics & Engineering ====================
    UnicodeSymbol {
        glyph: "±",
        name: "Plus-Minus",
        category: SymbolCategory::Math,
        keywords: "plus minus tolerance math",
    },
    UnicodeSymbol {
        glyph: "×",
        name: "Multiply",
        category: SymbolCategory::Math,
        keywords: "times multiply cross math",
    },
    UnicodeSymbol {
        glyph: "÷",
        name: "Divide",
        category: SymbolCategory::Math,
        keywords: "divide obelus math",
    },
    UnicodeSymbol {
        glyph: "≠",
        name: "Not Equal",
        category: SymbolCategory::Math,
        keywords: "not equal math",
    },
    UnicodeSymbol {
        glyph: "≈",
        name: "Approximately",
        category: SymbolCategory::Math,
        keywords: "approx almost equal math",
    },
    UnicodeSymbol {
        glyph: "≡",
        name: "Identical",
        category: SymbolCategory::Math,
        keywords: "equivalent identical math",
    },
    UnicodeSymbol {
        glyph: "≤",
        name: "Less or Equal",
        category: SymbolCategory::Math,
        keywords: "less than equal math",
    },
    UnicodeSymbol {
        glyph: "≥",
        name: "Greater or Equal",
        category: SymbolCategory::Math,
        keywords: "greater than equal math",
    },
    UnicodeSymbol {
        glyph: "∞",
        name: "Infinity",
        category: SymbolCategory::Math,
        keywords: "infinity math",
    },
    UnicodeSymbol {
        glyph: "√",
        name: "Square Root",
        category: SymbolCategory::Math,
        keywords: "sqrt root radical math",
    },
    UnicodeSymbol {
        glyph: "∑",
        name: "Summation",
        category: SymbolCategory::Math,
        keywords: "sum sigma math",
    },
    UnicodeSymbol {
        glyph: "∏",
        name: "Product",
        category: SymbolCategory::Math,
        keywords: "product pi math",
    },
    UnicodeSymbol {
        glyph: "∫",
        name: "Integral",
        category: SymbolCategory::Math,
        keywords: "integral calculus math",
    },
    UnicodeSymbol {
        glyph: "∂",
        name: "Partial Derivative",
        category: SymbolCategory::Math,
        keywords: "partial derivative math",
    },
    UnicodeSymbol {
        glyph: "∇",
        name: "Nabla / Gradient",
        category: SymbolCategory::Math,
        keywords: "nabla del gradient math",
    },
    UnicodeSymbol {
        glyph: "∆",
        name: "Increment / Delta",
        category: SymbolCategory::Math,
        keywords: "delta change difference math",
    },
    UnicodeSymbol {
        glyph: "°",
        name: "Degree",
        category: SymbolCategory::Math,
        keywords: "degree angle temperature celsius fahrenheit",
    },
    UnicodeSymbol {
        glyph: "′",
        name: "Prime / Feet",
        category: SymbolCategory::Math,
        keywords: "prime feet minutes",
    },
    UnicodeSymbol {
        glyph: "″",
        name: "Double Prime / Inches",
        category: SymbolCategory::Math,
        keywords: "double prime inches seconds",
    },
    UnicodeSymbol {
        glyph: "µ",
        name: "Micro",
        category: SymbolCategory::Math,
        keywords: "micro mu unit electrical uf ua",
    },
    UnicodeSymbol {
        glyph: "Ω",
        name: "Ohm",
        category: SymbolCategory::Math,
        keywords: "ohm resistance electrical omega",
    },
    UnicodeSymbol {
        glyph: "∠",
        name: "Angle",
        category: SymbolCategory::Math,
        keywords: "angle phase geometry math",
    },
    UnicodeSymbol {
        glyph: "⊥",
        name: "Perpendicular",
        category: SymbolCategory::Math,
        keywords: "perpendicular orthogonal ground math",
    },
    UnicodeSymbol {
        glyph: "∥",
        name: "Parallel",
        category: SymbolCategory::Math,
        keywords: "parallel geometry math",
    },
    UnicodeSymbol {
        glyph: "∅",
        name: "Diameter / Empty Set",
        category: SymbolCategory::Math,
        keywords: "diameter empty set null",
    },
    UnicodeSymbol {
        glyph: "⌀",
        name: "Diameter Sign",
        category: SymbolCategory::Math,
        keywords: "diameter bore hole pipe drill",
    },
    UnicodeSymbol {
        glyph: "∝",
        name: "Proportional To",
        category: SymbolCategory::Math,
        keywords: "proportional math",
    },
    UnicodeSymbol {
        glyph: "∴",
        name: "Therefore",
        category: SymbolCategory::Math,
        keywords: "therefore logic math",
    },
    UnicodeSymbol {
        glyph: "∵",
        name: "Because",
        category: SymbolCategory::Math,
        keywords: "because logic math",
    },
    UnicodeSymbol {
        glyph: "∈",
        name: "Element Of",
        category: SymbolCategory::Math,
        keywords: "element in set math",
    },
    UnicodeSymbol {
        glyph: "∉",
        name: "Not Element Of",
        category: SymbolCategory::Math,
        keywords: "not element set math",
    },
    UnicodeSymbol {
        glyph: "∩",
        name: "Intersection",
        category: SymbolCategory::Math,
        keywords: "intersection set math",
    },
    UnicodeSymbol {
        glyph: "∪",
        name: "Union",
        category: SymbolCategory::Math,
        keywords: "union set math",
    },
    UnicodeSymbol {
        glyph: "¬",
        name: "Logical NOT",
        category: SymbolCategory::Math,
        keywords: "not logic boolean",
    },
    UnicodeSymbol {
        glyph: "∧",
        name: "Logical AND",
        category: SymbolCategory::Math,
        keywords: "and logic boolean",
    },
    UnicodeSymbol {
        glyph: "∨",
        name: "Logical OR",
        category: SymbolCategory::Math,
        keywords: "or logic boolean",
    },
    UnicodeSymbol {
        glyph: "‰",
        name: "Per Mille",
        category: SymbolCategory::Math,
        keywords: "permille percent math",
    },
    UnicodeSymbol {
        glyph: "℃",
        name: "Celsius",
        category: SymbolCategory::Math,
        keywords: "celsius degree temperature",
    },
    UnicodeSymbol {
        glyph: "℉",
        name: "Fahrenheit",
        category: SymbolCategory::Math,
        keywords: "fahrenheit degree temperature",
    },
    // ==================== Greek Letters ====================
    UnicodeSymbol {
        glyph: "Α",
        name: "Alpha (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek alpha",
    },
    UnicodeSymbol {
        glyph: "Β",
        name: "Beta (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek beta",
    },
    UnicodeSymbol {
        glyph: "Γ",
        name: "Gamma (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek gamma",
    },
    UnicodeSymbol {
        glyph: "Δ",
        name: "Delta (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek delta",
    },
    UnicodeSymbol {
        glyph: "Ε",
        name: "Epsilon (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek epsilon",
    },
    UnicodeSymbol {
        glyph: "Ζ",
        name: "Zeta (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek zeta",
    },
    UnicodeSymbol {
        glyph: "Η",
        name: "Eta (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek eta",
    },
    UnicodeSymbol {
        glyph: "Θ",
        name: "Theta (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek theta",
    },
    UnicodeSymbol {
        glyph: "Ι",
        name: "Iota (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek iota",
    },
    UnicodeSymbol {
        glyph: "Κ",
        name: "Kappa (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek kappa",
    },
    UnicodeSymbol {
        glyph: "Λ",
        name: "Lambda (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek lambda",
    },
    UnicodeSymbol {
        glyph: "Μ",
        name: "Mu (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek mu",
    },
    UnicodeSymbol {
        glyph: "Ν",
        name: "Nu (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek nu",
    },
    UnicodeSymbol {
        glyph: "Ξ",
        name: "Xi (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek xi",
    },
    UnicodeSymbol {
        glyph: "Ο",
        name: "Omicron (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek omicron",
    },
    UnicodeSymbol {
        glyph: "Π",
        name: "Pi (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek pi",
    },
    UnicodeSymbol {
        glyph: "Ρ",
        name: "Rho (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek rho",
    },
    UnicodeSymbol {
        glyph: "Σ",
        name: "Sigma (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek sigma",
    },
    UnicodeSymbol {
        glyph: "Τ",
        name: "Tau (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek tau",
    },
    UnicodeSymbol {
        glyph: "Υ",
        name: "Upsilon (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek upsilon",
    },
    UnicodeSymbol {
        glyph: "Φ",
        name: "Phi (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek phi phase",
    },
    UnicodeSymbol {
        glyph: "Χ",
        name: "Chi (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek chi",
    },
    UnicodeSymbol {
        glyph: "Ψ",
        name: "Psi (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek psi",
    },
    UnicodeSymbol {
        glyph: "Ω",
        name: "Omega (Upper)",
        category: SymbolCategory::Greek,
        keywords: "greek omega ohm",
    },
    UnicodeSymbol {
        glyph: "α",
        name: "alpha",
        category: SymbolCategory::Greek,
        keywords: "greek alpha",
    },
    UnicodeSymbol {
        glyph: "β",
        name: "beta",
        category: SymbolCategory::Greek,
        keywords: "greek beta",
    },
    UnicodeSymbol {
        glyph: "γ",
        name: "gamma",
        category: SymbolCategory::Greek,
        keywords: "greek gamma",
    },
    UnicodeSymbol {
        glyph: "δ",
        name: "delta",
        category: SymbolCategory::Greek,
        keywords: "greek delta",
    },
    UnicodeSymbol {
        glyph: "ε",
        name: "epsilon",
        category: SymbolCategory::Greek,
        keywords: "greek epsilon",
    },
    UnicodeSymbol {
        glyph: "ζ",
        name: "zeta",
        category: SymbolCategory::Greek,
        keywords: "greek zeta",
    },
    UnicodeSymbol {
        glyph: "η",
        name: "eta",
        category: SymbolCategory::Greek,
        keywords: "greek eta efficiency",
    },
    UnicodeSymbol {
        glyph: "θ",
        name: "theta",
        category: SymbolCategory::Greek,
        keywords: "greek theta angle",
    },
    UnicodeSymbol {
        glyph: "ι",
        name: "iota",
        category: SymbolCategory::Greek,
        keywords: "greek iota",
    },
    UnicodeSymbol {
        glyph: "κ",
        name: "kappa",
        category: SymbolCategory::Greek,
        keywords: "greek kappa",
    },
    UnicodeSymbol {
        glyph: "λ",
        name: "lambda",
        category: SymbolCategory::Greek,
        keywords: "greek lambda wavelength",
    },
    UnicodeSymbol {
        glyph: "μ",
        name: "mu",
        category: SymbolCategory::Greek,
        keywords: "greek mu micro",
    },
    UnicodeSymbol {
        glyph: "ν",
        name: "nu",
        category: SymbolCategory::Greek,
        keywords: "greek nu frequency",
    },
    UnicodeSymbol {
        glyph: "ξ",
        name: "xi",
        category: SymbolCategory::Greek,
        keywords: "greek xi",
    },
    UnicodeSymbol {
        glyph: "ο",
        name: "omicron",
        category: SymbolCategory::Greek,
        keywords: "greek omicron",
    },
    UnicodeSymbol {
        glyph: "π",
        name: "pi",
        category: SymbolCategory::Greek,
        keywords: "greek pi",
    },
    UnicodeSymbol {
        glyph: "ρ",
        name: "rho",
        category: SymbolCategory::Greek,
        keywords: "greek rho resistivity",
    },
    UnicodeSymbol {
        glyph: "σ",
        name: "sigma",
        category: SymbolCategory::Greek,
        keywords: "greek sigma",
    },
    UnicodeSymbol {
        glyph: "τ",
        name: "tau",
        category: SymbolCategory::Greek,
        keywords: "greek tau torque",
    },
    UnicodeSymbol {
        glyph: "υ",
        name: "upsilon",
        category: SymbolCategory::Greek,
        keywords: "greek upsilon",
    },
    UnicodeSymbol {
        glyph: "φ",
        name: "phi",
        category: SymbolCategory::Greek,
        keywords: "greek phi phase",
    },
    UnicodeSymbol {
        glyph: "χ",
        name: "chi",
        category: SymbolCategory::Greek,
        keywords: "greek chi",
    },
    UnicodeSymbol {
        glyph: "ψ",
        name: "psi",
        category: SymbolCategory::Greek,
        keywords: "greek psi",
    },
    UnicodeSymbol {
        glyph: "ω",
        name: "omega",
        category: SymbolCategory::Greek,
        keywords: "greek omega angular",
    },
    // ==================== Superscript, Subscript & Fractions ====================
    UnicodeSymbol {
        glyph: "⁰",
        name: "Superscript 0",
        category: SymbolCategory::SuperSub,
        keywords: "super 0 power exponent",
    },
    UnicodeSymbol {
        glyph: "¹",
        name: "Superscript 1",
        category: SymbolCategory::SuperSub,
        keywords: "super 1 power exponent",
    },
    UnicodeSymbol {
        glyph: "²",
        name: "Superscript 2 (Squared)",
        category: SymbolCategory::SuperSub,
        keywords: "super 2 squared power mm2 m2",
    },
    UnicodeSymbol {
        glyph: "³",
        name: "Superscript 3 (Cubed)",
        category: SymbolCategory::SuperSub,
        keywords: "super 3 cubed power m3",
    },
    UnicodeSymbol {
        glyph: "⁴",
        name: "Superscript 4",
        category: SymbolCategory::SuperSub,
        keywords: "super 4 power",
    },
    UnicodeSymbol {
        glyph: "⁵",
        name: "Superscript 5",
        category: SymbolCategory::SuperSub,
        keywords: "super 5 power",
    },
    UnicodeSymbol {
        glyph: "⁶",
        name: "Superscript 6",
        category: SymbolCategory::SuperSub,
        keywords: "super 6 power",
    },
    UnicodeSymbol {
        glyph: "⁷",
        name: "Superscript 7",
        category: SymbolCategory::SuperSub,
        keywords: "super 7 power",
    },
    UnicodeSymbol {
        glyph: "⁸",
        name: "Superscript 8",
        category: SymbolCategory::SuperSub,
        keywords: "super 8 power",
    },
    UnicodeSymbol {
        glyph: "⁹",
        name: "Superscript 9",
        category: SymbolCategory::SuperSub,
        keywords: "super 9 power",
    },
    UnicodeSymbol {
        glyph: "⁺",
        name: "Superscript +",
        category: SymbolCategory::SuperSub,
        keywords: "super plus positive",
    },
    UnicodeSymbol {
        glyph: "⁻",
        name: "Superscript −",
        category: SymbolCategory::SuperSub,
        keywords: "super minus negative",
    },
    UnicodeSymbol {
        glyph: "ⁿ",
        name: "Superscript n",
        category: SymbolCategory::SuperSub,
        keywords: "super n power",
    },
    UnicodeSymbol {
        glyph: "₀",
        name: "Subscript 0",
        category: SymbolCategory::SuperSub,
        keywords: "sub 0 chemistry",
    },
    UnicodeSymbol {
        glyph: "₁",
        name: "Subscript 1",
        category: SymbolCategory::SuperSub,
        keywords: "sub 1 chemistry",
    },
    UnicodeSymbol {
        glyph: "₂",
        name: "Subscript 2",
        category: SymbolCategory::SuperSub,
        keywords: "sub 2 h2o co2 chemistry",
    },
    UnicodeSymbol {
        glyph: "₃",
        name: "Subscript 3",
        category: SymbolCategory::SuperSub,
        keywords: "sub 3 chemistry",
    },
    UnicodeSymbol {
        glyph: "₄",
        name: "Subscript 4",
        category: SymbolCategory::SuperSub,
        keywords: "sub 4 chemistry",
    },
    UnicodeSymbol {
        glyph: "₅",
        name: "Subscript 5",
        category: SymbolCategory::SuperSub,
        keywords: "sub 5",
    },
    UnicodeSymbol {
        glyph: "₆",
        name: "Subscript 6",
        category: SymbolCategory::SuperSub,
        keywords: "sub 6",
    },
    UnicodeSymbol {
        glyph: "₇",
        name: "Subscript 7",
        category: SymbolCategory::SuperSub,
        keywords: "sub 7",
    },
    UnicodeSymbol {
        glyph: "₈",
        name: "Subscript 8",
        category: SymbolCategory::SuperSub,
        keywords: "sub 8",
    },
    UnicodeSymbol {
        glyph: "₉",
        name: "Subscript 9",
        category: SymbolCategory::SuperSub,
        keywords: "sub 9",
    },
    UnicodeSymbol {
        glyph: "₊",
        name: "Subscript +",
        category: SymbolCategory::SuperSub,
        keywords: "sub plus",
    },
    UnicodeSymbol {
        glyph: "₋",
        name: "Subscript −",
        category: SymbolCategory::SuperSub,
        keywords: "sub minus",
    },
    UnicodeSymbol {
        glyph: "¼",
        name: "One Quarter (1/4)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 1/4 quarter inch",
    },
    UnicodeSymbol {
        glyph: "½",
        name: "One Half (1/2)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 1/2 half inch",
    },
    UnicodeSymbol {
        glyph: "¾",
        name: "Three Quarters (3/4)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 3/4 inch",
    },
    UnicodeSymbol {
        glyph: "⅛",
        name: "One Eighth (1/8)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 1/8 inch",
    },
    UnicodeSymbol {
        glyph: "⅜",
        name: "Three Eighths (3/8)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 3/8 inch",
    },
    UnicodeSymbol {
        glyph: "⅝",
        name: "Five Eighths (5/8)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 5/8 inch",
    },
    UnicodeSymbol {
        glyph: "⅞",
        name: "Seven Eighths (7/8)",
        category: SymbolCategory::SuperSub,
        keywords: "fraction 7/8 inch",
    },
    // ==================== Currency ====================
    UnicodeSymbol {
        glyph: "$",
        name: "Dollar",
        category: SymbolCategory::Currency,
        keywords: "dollar usd currency money",
    },
    UnicodeSymbol {
        glyph: "¢",
        name: "Cent",
        category: SymbolCategory::Currency,
        keywords: "cent currency money",
    },
    UnicodeSymbol {
        glyph: "€",
        name: "Euro",
        category: SymbolCategory::Currency,
        keywords: "euro eur currency money",
    },
    UnicodeSymbol {
        glyph: "£",
        name: "Pound Sterling",
        category: SymbolCategory::Currency,
        keywords: "pound gbp currency money",
    },
    UnicodeSymbol {
        glyph: "¥",
        name: "Yen / Yuan",
        category: SymbolCategory::Currency,
        keywords: "yen yuan jpy cny currency money",
    },
    UnicodeSymbol {
        glyph: "₹",
        name: "Indian Rupee",
        category: SymbolCategory::Currency,
        keywords: "rupee inr currency",
    },
    UnicodeSymbol {
        glyph: "₩",
        name: "Korean Won",
        category: SymbolCategory::Currency,
        keywords: "won krw currency",
    },
    UnicodeSymbol {
        glyph: "₽",
        name: "Ruble",
        category: SymbolCategory::Currency,
        keywords: "ruble rub currency",
    },
    UnicodeSymbol {
        glyph: "₿",
        name: "Bitcoin",
        category: SymbolCategory::Currency,
        keywords: "bitcoin btc crypto currency",
    },
    UnicodeSymbol {
        glyph: "₪",
        name: "Shekel",
        category: SymbolCategory::Currency,
        keywords: "shekel ils currency",
    },
    UnicodeSymbol {
        glyph: "฿",
        name: "Baht",
        category: SymbolCategory::Currency,
        keywords: "baht thb currency",
    },
    UnicodeSymbol {
        glyph: "₱",
        name: "Peso",
        category: SymbolCategory::Currency,
        keywords: "peso php currency",
    },
    UnicodeSymbol {
        glyph: "¤",
        name: "Generic Currency",
        category: SymbolCategory::Currency,
        keywords: "currency generic money",
    },
    // ==================== Marks, Stars, Checkmarks & Misc ====================
    UnicodeSymbol {
        glyph: "✓",
        name: "Checkmark",
        category: SymbolCategory::MarksTools,
        keywords: "check ok pass done yes",
    },
    UnicodeSymbol {
        glyph: "✔",
        name: "Heavy Checkmark",
        category: SymbolCategory::MarksTools,
        keywords: "check bold ok pass done",
    },
    UnicodeSymbol {
        glyph: "✕",
        name: "Multiply X",
        category: SymbolCategory::MarksTools,
        keywords: "x cross cancel no fail",
    },
    UnicodeSymbol {
        glyph: "✖",
        name: "Heavy X",
        category: SymbolCategory::MarksTools,
        keywords: "x bold cross cancel fail",
    },
    UnicodeSymbol {
        glyph: "★",
        name: "Solid Star",
        category: SymbolCategory::MarksTools,
        keywords: "star favorite rating",
    },
    UnicodeSymbol {
        glyph: "☆",
        name: "Outline Star",
        category: SymbolCategory::MarksTools,
        keywords: "star outline rating",
    },
    UnicodeSymbol {
        glyph: "♥",
        name: "Solid Heart",
        category: SymbolCategory::MarksTools,
        keywords: "heart love",
    },
    UnicodeSymbol {
        glyph: "♡",
        name: "Outline Heart",
        category: SymbolCategory::MarksTools,
        keywords: "heart outline",
    },
    UnicodeSymbol {
        glyph: "●",
        name: "Solid Circle",
        category: SymbolCategory::MarksTools,
        keywords: "dot bullet circle solid",
    },
    UnicodeSymbol {
        glyph: "○",
        name: "Outline Circle",
        category: SymbolCategory::MarksTools,
        keywords: "circle ring outline",
    },
    UnicodeSymbol {
        glyph: "■",
        name: "Solid Square",
        category: SymbolCategory::MarksTools,
        keywords: "square box solid",
    },
    UnicodeSymbol {
        glyph: "□",
        name: "Empty Checkbox",
        category: SymbolCategory::MarksTools,
        keywords: "square checkbox todo box",
    },
    UnicodeSymbol {
        glyph: "☑",
        name: "Checked Box",
        category: SymbolCategory::MarksTools,
        keywords: "checkbox checked done",
    },
    UnicodeSymbol {
        glyph: "◆",
        name: "Solid Diamond",
        category: SymbolCategory::MarksTools,
        keywords: "diamond rhombus",
    },
    UnicodeSymbol {
        glyph: "◇",
        name: "Outline Diamond",
        category: SymbolCategory::MarksTools,
        keywords: "diamond outline",
    },
    UnicodeSymbol {
        glyph: "⚠",
        name: "Warning Sign",
        category: SymbolCategory::MarksTools,
        keywords: "warning alert caution",
    },
    UnicodeSymbol {
        glyph: "⚡",
        name: "High Voltage",
        category: SymbolCategory::MarksTools,
        keywords: "lightning voltage power",
    },
    UnicodeSymbol {
        glyph: "☎",
        name: "Telephone",
        category: SymbolCategory::MarksTools,
        keywords: "phone call contact",
    },
    UnicodeSymbol {
        glyph: "✉",
        name: "Envelope / Mail",
        category: SymbolCategory::MarksTools,
        keywords: "mail email envelope",
    },
    UnicodeSymbol {
        glyph: "✂",
        name: "Scissors",
        category: SymbolCategory::MarksTools,
        keywords: "scissors cut",
    },
    UnicodeSymbol {
        glyph: "⚙",
        name: "Gear",
        category: SymbolCategory::MarksTools,
        keywords: "gear settings machine",
    },
    UnicodeSymbol {
        glyph: "⚓",
        name: "Anchor",
        category: SymbolCategory::MarksTools,
        keywords: "anchor marine",
    },
    UnicodeSymbol {
        glyph: "✈",
        name: "Airplane",
        category: SymbolCategory::MarksTools,
        keywords: "airplane travel flight",
    },
    UnicodeSymbol {
        glyph: "♪",
        name: "Music Note",
        category: SymbolCategory::MarksTools,
        keywords: "music audio note",
    },
    UnicodeSymbol {
        glyph: "☀",
        name: "Sun",
        category: SymbolCategory::MarksTools,
        keywords: "sun weather bright",
    },
    UnicodeSymbol {
        glyph: "❄",
        name: "Snowflake / Cold",
        category: SymbolCategory::MarksTools,
        keywords: "snowflake freezer cold ice",
    },
    UnicodeSymbol {
        glyph: "©",
        name: "Copyright",
        category: SymbolCategory::MarksTools,
        keywords: "copyright legal",
    },
    UnicodeSymbol {
        glyph: "®",
        name: "Registered",
        category: SymbolCategory::MarksTools,
        keywords: "registered trademark legal",
    },
    UnicodeSymbol {
        glyph: "™",
        name: "Trademark",
        category: SymbolCategory::MarksTools,
        keywords: "trademark tm legal",
    },
    UnicodeSymbol {
        glyph: "§",
        name: "Section",
        category: SymbolCategory::MarksTools,
        keywords: "section legal paragraph",
    },
    UnicodeSymbol {
        glyph: "¶",
        name: "Pilcrow",
        category: SymbolCategory::MarksTools,
        keywords: "paragraph pilcrow",
    },
    UnicodeSymbol {
        glyph: "•",
        name: "Bullet",
        category: SymbolCategory::MarksTools,
        keywords: "bullet dot list",
    },
    UnicodeSymbol {
        glyph: "№",
        name: "Numero",
        category: SymbolCategory::MarksTools,
        keywords: "number numero no",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_loader::{ImageLoadOptions, load_image_from_reader};

    #[test]
    fn every_builtin_vector_icon_renders_nonempty_bitmap() {
        let opts = ImageLoadOptions {
            target_height: Some(48),
            ..Default::default()
        };
        for icon in VECTOR_ICONS {
            let svg = icon.to_svg();
            let bmp = load_image_from_reader(svg.as_bytes(), &opts)
                .unwrap_or_else(|e| panic!("icon '{}' failed to render: {e}", icon.id));
            let thumbnail = crate::image_loader::icon_thumbnail(icon).unwrap();
            assert_eq!(
                bmp.to_rgba_image(),
                thumbnail.to_rgba_image(),
                "{}",
                icon.id
            );
            let bmp_ref = &bmp;
            let black = (0..bmp.height())
                .flat_map(|y| (0..bmp.width()).map(move |x| bmp_ref.get_pixel(x, y)))
                .filter(|&p| p)
                .count();
            assert!(black > 10, "icon '{}' rendered empty ({black} px)", icon.id);
        }
    }

    #[test]
    fn search_icons_finds_toolbox_and_electrical_icons() {
        assert!(find_icon("tool_wrench").is_some());
        assert!(find_icon("tool_screwdriver").is_some());
        assert!(find_icon("tool_socket").is_some());
        assert!(find_icon("tool_soldering_iron").is_some());
        let matches = search_icons("socket", SymbolCategory::MarksTools);
        assert!(matches.iter().any(|i| i.id == "tool_socket"));
    }
}
