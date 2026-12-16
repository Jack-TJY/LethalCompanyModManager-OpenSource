mod cache;
mod cover;
mod model;

use std::{cmp::Reverse, io::Read, path::PathBuf, sync::Mutex, time::Duration};

use lcmm_common::AppError;
use reqwest::{StatusCode, Url, blocking::Client};
use serde::de::DeserializeOwned;

pub use cache::{CatalogValue, Source};
pub use model::{Category, Dependency, Detail, PackageRef, PackageSummary, Page, Search, Sort};

use cache::{Cache, MAX_BYTES};
use model::{RemoteDetail, RemoteFilters, RemotePage, RemoteVersion, VersionDependencies};

const SITE: &str = "https://thunderstore.io";
const API: &str = "https://thunderstore.io/api/cyberstorm";
const COMMUNITY: &str = "lethal-company";

pub struct Catalog {
    cache: Cache,
    mod_covers: Cache,
    game_cover: Cache,
    client: Mutex<Option<Client>>,
}

impl Catalog {
    pub fn new(cache: PathBuf) -> Self {
        Self {
            mod_covers: Cache::images(cache.join("mod-covers-v1")),
            game_cover: Cache::images(cache.join("game-cover-v1")),
            cache: Cache::new(cache),
            client: Mutex::new(None),
        }
    }

    pub fn search(&self, args: &Search) -> Result<CatalogValue<Page>, AppError> {
        let query = args.query.trim();
        if query.chars().count() > 120 || query.chars().any(char::is_control) || args.page == 0 {
            return Err(AppError::CatalogInvalidQuery);
        }
        let mut url = api_url(&format!("/listing/{COMMUNITY}/"))?;
        {
            let mut params = url.query_pairs_mut();
            params
                .append_pair("ordering", args.sort.as_str())
                .append_pair("page", &args.page.to_string());
            if !query.is_empty() {
                params.append_pair("q", query);
            }
            if let Some(category) = args.category {
                params.append_pair("included_categories", &category.to_string());
            }
        }
        self.load::<RemotePage>(&url, args.refresh).map(|response| {
            response.map(|data| Page {
                page: args.page,
                count: data.count,
                has_next: data.next.is_some(),
                results: data.results,
            })
        })
    }

    pub fn categories(&self, refresh: bool) -> Result<CatalogValue<Vec<Category>>, AppError> {
        let url = api_url(&format!("/community/{COMMUNITY}/filters/"))?;
        self.load::<RemoteFilters>(&url, refresh).map(|response| {
            response.map(|mut data| {
                data.package_categories
                    .sort_by(|left, right| left.name.cmp(&right.name));
                data.package_categories
            })
        })
    }

    pub fn detail(
        &self,
        package: &PackageRef,
        refresh: bool,
    ) -> Result<CatalogValue<Detail>, AppError> {
        validate(package)?;
        let suffix = package
            .version
            .as_deref()
            .map(|version| format!("v/{version}/"))
            .unwrap_or_default();
        let url = api_url(&format!(
            "/listing/{COMMUNITY}/{}/{}/{suffix}",
            package.namespace, package.name
        ))?;
        let mut response = self.load::<RemoteDetail>(&url, refresh)?;
        let remote = &response.data;
        let prefix = format!("{}-{}-", remote.namespace, remote.name);
        let version = remote
            .full_version_name
            .strip_prefix(&prefix)
            .filter(|version| version_key(version).is_some())
            .ok_or(AppError::CatalogInvalidResponse)?;
        if remote.community_identifier != COMMUNITY
            || !remote.namespace.eq_ignore_ascii_case(&package.namespace)
            || !remote.name.eq_ignore_ascii_case(&package.name)
            || package
                .version
                .as_deref()
                .is_some_and(|expected| expected != version)
            || version_key(&remote.latest_version_number).is_none()
        {
            return Err(AppError::CatalogInvalidResponse);
        }

        let version = version.to_owned();
        if remote.dependency_count != remote.dependencies.len() {
            let url = Url::parse(&format!(
                "{SITE}/api/experimental/package/{}/{}/{version}/",
                package.namespace, package.name
            ))
            .map_err(|_| AppError::CatalogInvalidQuery)?;
            let full = self.load::<VersionDependencies>(&url, refresh)?;
            response.data.dependencies = complete_dependencies(remote, &full.data)?;
            response.fetched_at = response.fetched_at.min(full.fetched_at);
            response.source = match (response.source, full.source) {
                (Source::StaleCache, _) | (_, Source::StaleCache) => Source::StaleCache,
                (Source::Network, _) | (_, Source::Network) => Source::Network,
                _ => Source::Cache,
            };
        }
        Ok(response.map(|data| {
            let download_url = format!(
                "{SITE}/package/download/{}/{}/{version}/",
                data.namespace, data.name
            );
            Detail {
                package: PackageRef {
                    namespace: data.namespace,
                    name: data.name,
                    version: Some(version),
                },
                description: data.description,
                icon_url: data.icon_url,
                latest_version: data.latest_version_number,
                download_count: data.download_count,
                size: data.size,
                categories: data.categories,
                dependencies: data.dependencies,
                is_deprecated: data.is_deprecated,
                download_url,
            }
        }))
    }

    pub fn resolve_link(
        &self,
        link: &str,
        refresh: bool,
    ) -> Result<CatalogValue<Detail>, AppError> {
        self.detail(&parse_link(link)?, refresh)
    }

    pub fn versions(
        &self,
        package: &PackageRef,
        refresh: bool,
    ) -> Result<CatalogValue<Vec<String>>, AppError> {
        validate(package)?;
        let url = api_url(&format!(
            "/package/{}/{}/versions/",
            package.namespace, package.name
        ))?;
        self.load::<Vec<RemoteVersion>>(&url, refresh)
            .map(|response| {
                response.map(|data| {
                    let mut versions: Vec<_> = data
                        .into_iter()
                        .filter_map(|item| {
                            version_key(&item.version_number).map(|key| (key, item.version_number))
                        })
                        .collect();
                    versions.sort_unstable_by_key(|(key, _)| Reverse(*key));
                    versions.dedup_by(|left, right| left.1 == right.1);
                    versions.into_iter().map(|(_, version)| version).collect()
                })
            })
    }

    fn load<T: DeserializeOwned>(
        &self,
        url: &Url,
        refresh: bool,
    ) -> Result<CatalogValue<T>, AppError> {
        self.cache.get(url.as_str(), refresh, || {
            self.request(url, "application/json")
        })
    }

    fn request(&self, url: &Url, accept: &str) -> Result<Vec<u8>, AppError> {
        let response = self
            .client()?
            .get(url.clone())
            .header("Accept", accept)
            .send()
            .map_err(|_| AppError::CatalogUnavailable)?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => return Err(AppError::CatalogNotFound),
            StatusCode::BAD_REQUEST => return Err(AppError::CatalogInvalidQuery),
            StatusCode::TOO_MANY_REQUESTS => return Err(AppError::CatalogBusy),
            _ => return Err(AppError::CatalogUnavailable),
        }
        if response
            .content_length()
            .is_some_and(|bytes| bytes > MAX_BYTES as u64)
        {
            return Err(AppError::CatalogInvalidResponse);
        }
        let mut bytes = Vec::new();
        response
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| AppError::CatalogUnavailable)?;
        Ok(bytes)
    }

    fn client(&self) -> Result<Client, AppError> {
        let mut stored = self.client.lock().map_err(|_| AppError::OperationFailed)?;
        if let Some(client) = stored.as_ref() {
            return Ok(client.clone());
        }
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!(
                "LethalCompanyModManager/",
                env!("CARGO_PKG_VERSION")
            ))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| AppError::CatalogUnavailable)?;
        *stored = Some(client.clone());
        Ok(client)
    }
}

fn api_url(path: &str) -> Result<Url, AppError> {
    Url::parse(&format!("{API}{path}")).map_err(|_| AppError::CatalogInvalidQuery)
}

fn complete_dependencies(
    listing: &RemoteDetail,
    full: &VersionDependencies,
) -> Result<Vec<Dependency>, AppError> {
    let invalid = AppError::CatalogInvalidResponse;
    if full.full_name != listing.full_version_name
        || full.dependencies.len() != listing.dependency_count
    {
        return Err(invalid);
    }
    let mut preview: std::collections::HashMap<_, _> = listing
        .dependencies
        .iter()
        .map(|dep| {
            (
                format!("{}-{}-{}", dep.namespace, dep.name, dep.version_number)
                    .to_ascii_lowercase(),
                dep.is_unavailable,
            )
        })
        .collect();
    let mut dependencies = Vec::with_capacity(full.dependencies.len());
    for declared in &full.dependencies {
        let (package, version) = declared.rsplit_once('-').ok_or(invalid)?;
        let (namespace, name) = package.split_once('-').ok_or(invalid)?;
        if !identifier(namespace) || !identifier(name) || version_key(version).is_none() {
            return Err(invalid);
        }
        dependencies.push(Dependency {
            namespace: namespace.to_owned(),
            name: name.to_owned(),
            version_number: version.to_owned(),
            is_unavailable: preview
                .remove(&declared.to_ascii_lowercase())
                .unwrap_or(false),
        });
    }
    if !preview.is_empty() {
        return Err(invalid);
    }
    Ok(dependencies)
}

fn validate(package: &PackageRef) -> Result<(), AppError> {
    if !identifier(&package.namespace)
        || !identifier(&package.name)
        || package
            .version
            .as_deref()
            .is_some_and(|version| version_key(version).is_none())
    {
        return Err(AppError::CatalogInvalidLink);
    }
    Ok(())
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn version_key(version: &str) -> Option<[u32; 3]> {
    let mut items = version.split('.');
    let mut key = [0; 3];
    for item in &mut key {
        let value = items.next()?;
        if value.is_empty()
            || !value.bytes().all(|byte| byte.is_ascii_digit())
            || (value.starts_with('0') && value.len() > 1)
        {
            return None;
        }
        *item = value.parse().ok()?;
    }
    items.next().is_none().then_some(key)
}

fn parse_link(link: &str) -> Result<PackageRef, AppError> {
    let invalid = AppError::CatalogInvalidLink;
    let link = link.trim();
    if link.len() > 2048 || link.contains('\\') {
        return Err(invalid);
    }
    let url = Url::parse(link).map_err(|_| invalid)?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("thunderstore.io" | "old.thunderstore.io")
        )
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid);
    }

    let mut path: Vec<_> = url.path_segments().ok_or(invalid)?.collect();
    if path.last() == Some(&"") {
        path.pop();
    }
    let (namespace, name, version) = match path.as_slice() {
        ["c", COMMUNITY, "p", namespace, name] | ["package", namespace, name] => {
            (*namespace, *name, None)
        }
        ["c", COMMUNITY, "p", namespace, name, "v", version]
        | ["package", namespace, name, "v", version] => (*namespace, *name, Some(*version)),
        _ => return Err(invalid),
    };
    let package = PackageRef {
        namespace: namespace.to_owned(),
        name: name.to_owned(),
        version: version.map(str::to_owned),
    };
    validate(&package)?;
    Ok(package)
}

/// Parses the exact versioned install URI emitted by Thunderstore's web pages.
pub fn parse_install_uri(uri: &str) -> Result<PackageRef, AppError> {
    let invalid = AppError::CatalogInvalidLink;
    // Split the raw URI so URL normalization cannot make foreign hosts, escapes or
    // dot segments look like a valid install request.
    let (scheme, route) = uri.split_once("://").ok_or(invalid)?;
    if uri.len() > 2048 || !scheme.eq_ignore_ascii_case("ror2mm") {
        return Err(invalid);
    }
    let parts: Vec<_> = route
        .strip_suffix('/')
        .unwrap_or(route)
        .split('/')
        .collect();
    let ["v1", "install", "thunderstore.io", namespace, name, version] = parts.as_slice() else {
        return Err(invalid);
    };
    let package = PackageRef {
        namespace: (*namespace).to_owned(),
        name: (*name).to_owned(),
        version: Some((*version).to_owned()),
    };
    validate(&package)?;
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURRENT: &str = "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/";
    const HISTORICAL: &str =
        "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.13.0/";

    #[test]
    fn parses_versioned_thunderstore_install_uris_without_normalizing_input() {
        let url = "ror2mm://v1/install/thunderstore.io/notnotnotswipez/MoreCompany/1.13.0/";
        let request = parse_install_uri(url).unwrap();
        assert_eq!(request.namespace, "notnotnotswipez");
        assert_eq!(request.name, "MoreCompany");
        assert_eq!(request.version.as_deref(), Some("1.13.0"));
        for ignored in [
            "https://v1/install/thunderstore.io/A/B/1.2.3/",
            "ror2mm://v2/install/thunderstore.io/A/B/1.2.3/",
            "ror2mm://v1/install/foreign.example/A/B/1.2.3/",
            "ror2mm://v1/install/thunderstore.io:443/A/B/1.2.3/",
            "ror2mm://v1/install/thunderstore.io/A/../B/1.2.3/",
            "ror2mm://v1/install/thunderstore.io/A/%42/1.2.3/",
            "ror2mm://v1/install/thunderstore.io/A/B/1.2.3/?q=1",
            "ror2mm://v1/install/thunderstore.io/A/B/1.2.3#tail",
            "ror2mm://v1/install/thunderstore.io/A/B/1.2/",
            "ror2mm://v1/install/thunderstore.io/A/B/1.2.3/\n",
        ] {
            assert!(
                matches!(
                    parse_install_uri(ignored),
                    Err(AppError::CatalogInvalidLink)
                ),
                "{ignored}"
            );
        }
    }

    #[test]
    fn completes_truncated_listing_from_the_selected_versions_cached_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = Catalog::new(temp.path().into());
        let package = parse_link("https://thunderstore.io/package/Fixture/Root/v/1.0.0/").unwrap();
        let listing = serde_json::json!({
            "community_identifier": COMMUNITY, "namespace": "Fixture", "name": "Root",
            "description": "", "latest_version_number": "2.0.0", "full_version_name": "Fixture-Root-1.0.0",
            "download_count": 0, "size": 10, "categories": [], "is_deprecated": false,
            "dependency_count": 2, "dependencies": [{
                "namespace": "Fixture", "name": "First", "version_number": "1.0.0", "is_unavailable": true
            }]
        });
        let _: CatalogValue<RemoteDetail> = catalog
            .cache
            .get(
                &format!("{API}/listing/{COMMUNITY}/Fixture/Root/v/1.0.0/"),
                false,
                || Ok(listing.to_string().into_bytes()),
            )
            .unwrap();
        let full_url = format!("{SITE}/api/experimental/package/Fixture/Root/1.0.0/");
        for (identity, names, valid) in [
            (
                "Fixture-Root-1.0.0",
                ["Fixture-Second-1.2.0", "Fixture-First-1.0.0"],
                true,
            ),
            (
                "Fixture-Root-2.0.0",
                ["Fixture-Second-1.2.0", "Fixture-First-1.0.0"],
                false,
            ),
            (
                "Fixture-Root-1.0.0",
                ["Fixture-Second-1.2.0", "Fixture-Third-1.0.0"],
                false,
            ),
        ] {
            let _: CatalogValue<VersionDependencies> = catalog
                .cache
                .get(&full_url, true, || {
                    Ok(
                        serde_json::json!({"full_name": identity, "dependencies": names})
                            .to_string()
                            .into_bytes(),
                    )
                })
                .unwrap();
            let result = catalog.detail(&package, false);
            if valid {
                let detail = result.unwrap();
                assert!(matches!(detail.source, Source::Cache));
                assert_eq!(detail.data.dependencies.len(), 2);
                assert_eq!(detail.data.dependencies[0].name, "Second");
                assert!(detail.data.dependencies[1].is_unavailable);
            } else {
                assert!(matches!(result, Err(AppError::CatalogInvalidResponse)));
            }
        }
    }

    #[test]
    fn accepts_current_and_versioned_links() {
        let current = parse_link(CURRENT).unwrap();
        assert_eq!(current.name, "MoreCompany");
        assert!(current.version.is_none());
        let historical = parse_link(HISTORICAL).unwrap();
        assert_eq!(historical.version.as_deref(), Some("1.13.0"));
        let legacy =
            parse_link("https://old.thunderstore.io/package/A_team/A_Mod/?share=1#readme").unwrap();
        assert_eq!(legacy.namespace, "A_team");
    }

    #[test]
    fn rejects_wrong_communities_and_untrusted_or_malformed_links() {
        for url in [
            "https://thunderstore.io/c/valheim/p/Test/Test/",
            "https://thunderstore.io.example.com/c/lethal-company/p/Test/Test/",
            "http://thunderstore.io/c/lethal-company/p/Test/Test/",
            "https://abc@thunderstore.io/c/lethal-company/p/Test/Test/",
            "https://thunderstore.io:8080/c/lethal-company/p/Test/Test/",
            "https://thunderstore.io/c/lethal-company/p/Test%2fOther/Test/",
            "https://thunderstore.io/c/lethal-company/p/Test/Test/v/+1.0.0/",
            "https://thunderstore.io/c/lethal-company/p/Test/Test/v/1.02.0/",
            "https://thunderstore.io/package/download/Test/Test/1.0.0/",
            "https://thunderstore.io/c/lethal-company/p/Test//Test/",
        ] {
            assert!(
                matches!(parse_link(url), Err(AppError::CatalogInvalidLink)),
                "{url}"
            );
        }
    }

    #[test]
    #[ignore = "requires the live Thunderstore API"]
    fn live_catalog_smoke() {
        let cache = tempfile::tempdir().unwrap();
        let catalog = Catalog::new(cache.path().to_owned());
        let categories = catalog.categories(false).unwrap();
        let filter = categories
            .data
            .into_iter()
            .find(|entry| entry.name == "BepInEx")
            .unwrap();
        let mut query = Search {
            query: "MoreCompany".into(),
            category: Some(filter.id.parse().unwrap()),
            sort: Sort::MostDownloaded,
            page: 1,
            refresh: false,
        };
        let page = catalog.search(&query).unwrap();
        assert!(matches!(page.source, Source::Network));
        let listed = page
            .data
            .results
            .iter()
            .find(|item| item.name == "MoreCompany")
            .unwrap();
        assert!(
            catalog
                .cover(Some(listed.icon_url.as_deref().unwrap()))
                .unwrap()
                .starts_with(b"\x89PNG\r\n\x1a\n")
        );
        assert_eq!(&catalog.cover(None).unwrap()[8..12], b"WEBP");
        assert!(matches!(
            catalog.search(&query).unwrap().source,
            Source::Cache
        ));
        query.category = None;
        query.page = 2;
        assert_eq!(catalog.search(&query).unwrap().data.page, 2);
        query.query = "lcmm-no-results-fixture-8abbbb557771".into();
        query.page = 1;
        assert!(catalog.search(&query).unwrap().data.results.is_empty());

        let current = catalog.resolve_link(CURRENT, false).unwrap().data;
        assert_eq!(current.icon_url, listed.icon_url);
        assert!(
            current
                .dependencies
                .iter()
                .any(|item| item.name == "BepInExPack")
        );
        let selected = catalog.resolve_link(HISTORICAL, false).unwrap().data;
        assert_eq!(selected.package.version.as_deref(), Some("1.13.0"));
        let versions = catalog.versions(&selected.package, false).unwrap().data;
        assert!(versions.iter().any(|version| version == "1.13.0"));
        assert_eq!(versions.first(), Some(&current.latest_version));
    }
}
