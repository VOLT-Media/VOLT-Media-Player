//! All clients use server-owned recommendation queries; no client-side preference model.
pub const RECOMMENDATIONS_QUERY: &str =
    r#"query Recommendations($input: RecommendationQueryInput) { recommendations(input:$input) }"#;
pub const RECOMMENDATION_INTERACTIONS_MUTATION: &str = r#"mutation RecommendationInteractions($events:[RecommendationInteractionInput!]!) { recordRecommendationInteractions(events:$events) }"#;
pub const RECOMMENDATION_INSIGHTS_QUERY: &str =
    r#"query RecommendationInsights { recommendationInsights }"#;
pub const RECOMMENDATION_TARGET_QUERY: &str =
    r#"query RecommendationTarget($itemRef:String!) { recommendationTarget(itemRef:$itemRef) }"#;

pub const DISCOVERY_CATEGORIES_QUERY: &str = r#"query DiscoveryCategories($kind:String) { discoveryCategories(kind:$kind) }"#;
pub const DISCOVERY_CATEGORY_QUERY: &str = r#"query DiscoveryCategory($categoryId:String!,$kind:String) { discoveryCategory(categoryId:$categoryId,kind:$kind) }"#;

pub const DISCOVERY_HOME_QUERY: &str = r#"query DiscoveryHome($kind:String) { discoveryHome(kind:$kind) }"#;
pub const DISCOVERY_NAVIGATION_QUERY: &str = r#"query DiscoveryNavigation { discoveryNavigation }"#;

pub const DISCOVERY_CATALOG_QUERY: &str = r#"query DiscoveryCatalog($kind:String,$offset:Int) { discoveryCatalog(kind:$kind,offset:$offset) }"#;
