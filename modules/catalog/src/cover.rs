use lcmm_common::AppError;
use reqwest::Url;

use crate::Catalog;

const GAME_COVER: &str =
    "https://ccdn.thunderstore.io/assets/lethal-company/lethal-company-cover-360x480.webp";

impl Catalog {
    pub fn cover(&self, icon_url: Option<&str>) -> Result<Vec<u8>, AppError> {
        let (url, cache, mime) = match icon_url {
            Some(icon_url) => (mod_cover_url(icon_url)?, &self.mod_covers, "image/png"),
            None => (
                Url::parse(GAME_COVER).map_err(|_| AppError::CatalogInvalidResponse)?,
                &self.game_cover,
                "image/webp",
            ),
        };
        let value = cache.get_decoded(
            url.as_str(),
            false,
            || self.request(&url, mime),
            |bytes| {
                if match icon_url {
                    Some(_) => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                    None => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                } {
                    Ok(bytes.to_vec())
                } else {
                    Err(AppError::CatalogInvalidResponse)
                }
            },
        )?;
        Ok(value.data)
    }
}

fn mod_cover_url(input: &str) -> Result<Url, AppError> {
    let invalid = AppError::CatalogInvalidResponse;
    if input.len() > 512 || input.contains('\\') {
        return Err(invalid);
    }
    let url = Url::parse(input).map_err(|_| invalid)?;
    let file = url
        .path()
        .strip_prefix("/live/repository/icons/")
        .and_then(|file| file.strip_suffix(".png"))
        .ok_or(invalid)?;
    if url.scheme() != "https"
        || url.host_str() != Some("ccdn.thunderstore.io")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || file.is_empty()
        || !file
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(invalid);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_png_icons_on_the_thunderstore_cdn() {
        assert!(
            mod_cover_url(
                "https://ccdn.thunderstore.io/live/repository/icons/A-Team_Mod-1.0.0.png"
            )
            .is_ok()
        );
        for input in [
            "",
            "http://ccdn.thunderstore.io/live/repository/icons/Test.png",
            "https://ccdn.thunderstore.io.example.org/live/repository/icons/Test.png",
            "https://other@ccdn.thunderstore.io/live/repository/icons/Test.png",
            "https://ccdn.thunderstore.io:8080/live/repository/icons/Test.png",
            "https://ccdn.thunderstore.io/live/repository/icons/Test.svg",
            "https://ccdn.thunderstore.io/live/repository/icons/A/Test.png",
            "https://ccdn.thunderstore.io/live/repository/icons/A%2fTest.png",
            "https://ccdn.thunderstore.io/live/repository/icons/Test.png?other=true",
            GAME_COVER,
        ] {
            assert!(mod_cover_url(input).is_err(), "{input}");
        }
    }
}
