use pomar_image::platform::{
    classify_platform, unsupported_platform_error, Platform, PlatformRole,
};
use serde_json::Value;

#[test]
fn portable_platform_roles() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-platform-role.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let p = &case["platform"];
        let platform = p.as_object().map(|_| Platform {
            os: p["os"].as_str().unwrap_or_default(),
            architecture: p["architecture"].as_str().unwrap_or_default(),
            variant: p["variant"].as_str().unwrap_or_default(),
        });
        let expected = match case["role"].as_str() {
            Some("image") => PlatformRole::Image,
            Some("attestation") => PlatformRole::Attestation,
            Some("unsupported") => PlatformRole::Unsupported,
            other => panic!("unexpected fixture role {other:?}"),
        };
        assert_eq!(
            classify_platform(platform.as_ref()),
            expected,
            "{}",
            case["id"]
        );
        if expected == PlatformRole::Unsupported {
            assert_eq!(
                unsupported_platform_error(platform.as_ref()),
                case["diagnostic"].as_str().unwrap(),
                "{}",
                case["id"]
            );
        }
    }
}
