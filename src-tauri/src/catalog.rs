use std::sync::Arc;

use lcmm_catalog::{Catalog, CatalogValue, Category, Detail, PackageRef, Page, Search};
use lcmm_common::AppError;
use tauri::{State, ipc::Response};

use crate::prototype::blocking;

#[tauri::command]
pub async fn catalog_categories(
    catalog: State<'_, Arc<Catalog>>,
    refresh: bool,
) -> Result<CatalogValue<Vec<Category>>, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.categories(refresh)).await
}

#[tauri::command]
pub async fn catalog_search(
    catalog: State<'_, Arc<Catalog>>,
    search: Search,
) -> Result<CatalogValue<Page>, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.search(&search)).await
}

#[tauri::command]
pub async fn catalog_detail(
    catalog: State<'_, Arc<Catalog>>,
    package: PackageRef,
    refresh: bool,
) -> Result<CatalogValue<Detail>, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.detail(&package, refresh)).await
}

#[tauri::command]
pub async fn catalog_resolve_link(
    catalog: State<'_, Arc<Catalog>>,
    link: String,
    refresh: bool,
) -> Result<CatalogValue<Detail>, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.resolve_link(&link, refresh)).await
}

#[tauri::command]
pub async fn catalog_versions(
    catalog: State<'_, Arc<Catalog>>,
    package: PackageRef,
) -> Result<CatalogValue<Vec<String>>, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.versions(&package, false)).await
}

#[tauri::command]
pub async fn catalog_cover(
    catalog: State<'_, Arc<Catalog>>,
    icon_url: Option<String>,
) -> Result<Response, AppError> {
    let catalog = catalog.inner().clone();
    blocking(move || catalog.cover(icon_url.as_deref()))
        .await
        .map(Response::new)
}
