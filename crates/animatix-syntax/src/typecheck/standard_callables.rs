use std::collections::HashMap;
use std::sync::LazyLock;

use animatix_core::callable::ArgumentParameter;

/// A parameter type prepared for syntax-level call checks.
pub(crate) struct CallableParamType<'a> {
    pub(super) name: &'a str,
    pub(super) ty: crate::typing::Type,
    pub(super) optional: bool,
    pub(super) variadic: bool,
}

/// Standard callable signature converted from the canonical descriptor table
/// once, rather than once for every call on each analyzer update.
pub(crate) struct StandardCallableSignature {
    pub(super) params: Vec<CallableParamType<'static>>,
    pub(super) binding_params: Vec<ArgumentParameter<'static>>,
}

static STANDARD_CALLABLE_SIGNATURES: LazyLock<HashMap<String, StandardCallableSignature>> =
    LazyLock::new(|| {
        animatix_core::builtins::callable::callables()
            .iter()
            .map(|descriptor| {
                let params = descriptor
                    .params
                    .iter()
                    .map(|param| CallableParamType {
                        name: param.name.as_str(),
                        ty: crate::typing::Type::from_callable_type(&param.ty),
                        optional: param.optional || param.default.is_some(),
                        variadic: param.variadic,
                    })
                    .collect::<Vec<_>>();
                let binding_params = params
                    .iter()
                    .map(|param| ArgumentParameter {
                        name: param.name,
                        variadic: param.variadic,
                    })
                    .collect();
                let key = if descriptor.namespace == "std" {
                    descriptor.name.clone()
                } else {
                    descriptor.qualified_name()
                };
                (
                    key,
                    StandardCallableSignature {
                        params,
                        binding_params,
                    },
                )
            })
            .collect()
    });

pub(crate) fn standard_callable_signature(
    name: &str,
) -> Option<&'static StandardCallableSignature> {
    let name = name.strip_prefix("std::").unwrap_or(name);
    STANDARD_CALLABLE_SIGNATURES.get(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_callables_do_not_clobber_prelude_signatures() {
        for bare in ["min", "max", "std::min", "std::max"] {
            let sig = standard_callable_signature(bare)
                .unwrap_or_else(|| panic!("missing prelude signature for `{bare}`"));
            assert_eq!(sig.params.len(), 2, "`{bare}` must keep 2-arg scalar signature");
            assert_eq!(sig.params[0].name, "a");
            assert_eq!(sig.params[1].name, "b");
        }

        for qualified in ["stats::min", "stats::max"] {
            let sig = standard_callable_signature(qualified)
                .unwrap_or_else(|| panic!("missing domain signature for `{qualified}`"));
            assert_eq!(sig.params.len(), 1, "`{qualified}` must keep 1-arg list signature");
            assert_eq!(sig.params[0].name, "values");
        }

        let damp = standard_callable_signature("phys::damp").expect("phys::damp signature");
        assert_eq!(damp.params.len(), 4);
        assert!(
            standard_callable_signature("damp").is_none(),
            "domain-only callable `damp` must not resolve bare"
        );

        let bezier3 =
            standard_callable_signature("curve::bezier3").expect("curve::bezier3 signature");
        assert_eq!(bezier3.params.len(), 5);
    }
}
