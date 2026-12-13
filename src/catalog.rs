pub struct CatalogEntry {
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
}

const PREVIEW_CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        name: "Crude Ampoule",
        category: "Item",
        description:
            "Preview record only. The production database is not wired into this port yet.",
    },
    CatalogEntry {
        name: "Foraging Basket",
        category: "Item",
        description:
            "Preview record only. The production database is not wired into this port yet.",
    },
    CatalogEntry {
        name: "The Chateau",
        category: "Map",
        description: "Preview record only. Map data and marker rendering are not ported yet.",
    },
    CatalogEntry {
        name: "Journal",
        category: "Feature",
        description: "Journal OCR and quest synchronization are not ported yet.",
    },
    CatalogEntry {
        name: "Quest markers",
        category: "Feature",
        description: "Quest tracking and in-game marker rendering are not ported yet.",
    },
];

pub fn entry(index: usize) -> Option<&'static CatalogEntry> {
    PREVIEW_CATALOG.get(index)
}

pub fn search(query: &str) -> Vec<(usize, &'static CatalogEntry)> {
    PREVIEW_CATALOG
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            query.trim().is_empty()
                || item.name.to_lowercase().contains(&query.to_lowercase())
                || item.category.to_lowercase().contains(&query.to_lowercase())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_is_case_insensitive_and_matches_category() {
        assert_eq!(search("AMPoule").len(), 1);
        assert_eq!(search("feature").len(), 2);
    }

    #[test]
    fn blank_search_returns_entire_preview_catalog() {
        assert_eq!(search(" ").len(), PREVIEW_CATALOG.len());
    }
}
