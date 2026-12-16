use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageRef {
    pub namespace: String,
    pub name: String,
    pub version: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    #[default]
    MostDownloaded,
    LastUpdated,
    Newest,
    TopRated,
}

impl Sort {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::MostDownloaded => "most-downloaded",
            Self::LastUpdated => "last-updated",
            Self::Newest => "newest",
            Self::TopRated => "top-rated",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Search {
    pub query: String,
    pub category: Option<u32>,
    pub sort: Sort,
    pub page: u32,
    pub refresh: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct PackageSummary {
    pub namespace: String,
    pub name: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub download_count: u64,
    pub categories: Vec<Category>,
    pub last_updated: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub page: u32,
    pub count: u64,
    pub has_next: bool,
    pub results: Vec<PackageSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct Dependency {
    pub namespace: String,
    pub name: String,
    pub version_number: String,
    pub is_unavailable: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub package: PackageRef,
    pub description: String,
    pub icon_url: Option<String>,
    pub latest_version: String,
    pub download_count: u64,
    pub size: u64,
    pub categories: Vec<Category>,
    pub dependencies: Vec<Dependency>,
    pub is_deprecated: bool,
    pub download_url: String,
}

#[derive(Deserialize)]
pub(crate) struct RemotePage {
    pub(crate) count: u64,
    pub(crate) next: Option<String>,
    pub(crate) results: Vec<PackageSummary>,
}

#[derive(Deserialize)]
pub(crate) struct RemoteFilters {
    pub(crate) package_categories: Vec<Category>,
}

#[derive(Deserialize)]
pub(crate) struct RemoteDetail {
    pub(crate) community_identifier: String,
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) icon_url: Option<String>,
    pub(crate) latest_version_number: String,
    pub(crate) full_version_name: String,
    pub(crate) download_count: u64,
    pub(crate) size: u64,
    pub(crate) categories: Vec<Category>,
    pub(crate) dependency_count: usize,
    pub(crate) dependencies: Vec<Dependency>,
    pub(crate) is_deprecated: bool,
}

#[derive(Deserialize)]
pub(crate) struct VersionDependencies {
    pub(crate) full_name: String,
    pub(crate) dependencies: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct RemoteVersion {
    pub(crate) version_number: String,
}
