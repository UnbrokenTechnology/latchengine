//! The `#[benchmark]` attribute. Use it through the `benchmark` crate.

use proc_macro::TokenStream;
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{parse_macro_input, Error, Expr, ExprArray, FnArg, Ident, ItemFn, Path, Token, Type};

#[derive(Default)]
struct Options {
    setup: Option<Path>,
    args: Option<ExprArray>,
    fresh: bool,
}

impl Parse for Options {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut options = Self::default();
        while !input.is_empty() {
            let name: Ident = input.parse()?;
            match name.to_string().as_str() {
                "setup" => {
                    input.parse::<Token![=]>()?;
                    options.setup = Some(input.parse()?);
                }
                "args" => {
                    input.parse::<Token![=]>()?;
                    match input.parse::<Expr>()? {
                        Expr::Array(array) => options.args = Some(array),
                        other => {
                            return Err(Error::new_spanned(other, "expected a list: args = [1, 2]"))
                        }
                    }
                }
                "fresh" => options.fresh = true,
                _ => {
                    return Err(Error::new(
                        name.span(),
                        "expected `setup`, `args` or `fresh`",
                    ))
                }
            }
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(options)
    }
}

/// Marks a function as a benchmark. See the `benchmark` crate.
#[proc_macro_attribute]
pub fn benchmark(attributes: TokenStream, item: TokenStream) -> TokenStream {
    let options = parse_macro_input!(attributes as Options);
    let function = parse_macro_input!(item as ItemFn);
    expand(options, function)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn expand(options: Options, function: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let signature = &function.sig;
    if signature.asyncness.is_some()
        || signature.unsafety.is_some()
        || !signature.generics.params.is_empty()
    {
        return Err(Error::new_spanned(
            signature,
            "a benchmark is a plain function: not async, unsafe or generic",
        ));
    }
    let takes_state = match signature.inputs.len() {
        0 => false,
        1 => match &signature.inputs[0] {
            FnArg::Typed(arg) if matches!(&*arg.ty, Type::Reference(r) if r.mutability.is_some()) => {
                true
            }
            other => {
                return Err(Error::new_spanned(
                    other,
                    "the parameter must be `&mut` what `setup` returns",
                ))
            }
        },
        _ => {
            return Err(Error::new_spanned(
                &signature.inputs,
                "a benchmark takes at most one parameter",
            ))
        }
    };
    let name = &signature.ident;
    let fresh = options.fresh;
    let cases = match (takes_state, &options.setup, &options.args) {
        (false, None, None) if !fresh => quote! {
            runner.case(name, false, &mut || ::std::boxed::Box::new(|| {
                ::std::hint::black_box(#name());
            }));
        },
        (false, ..) => {
            return Err(Error::new_spanned(
                signature,
                "`setup`, `args` and `fresh` need a `&mut` parameter",
            ));
        }
        (true, None, _) => {
            return Err(Error::new_spanned(
                signature,
                "say what builds the parameter: #[benchmark(setup = ...)]",
            ));
        }
        (true, Some(setup), None) => quote! {
            runner.case(name, #fresh, &mut || {
                let mut state = #setup();
                ::std::boxed::Box::new(move || {
                    ::std::hint::black_box(#name(&mut state));
                })
            });
        },
        (true, Some(setup), Some(args)) => quote! {
            for arg in #args {
                runner.case(&::std::format!("{name}/{arg}"), #fresh, &mut || {
                    let mut state = #setup(arg);
                    ::std::boxed::Box::new(move || {
                        ::std::hint::black_box(#name(&mut state));
                    })
                });
            }
        },
    };
    Ok(quote! {
        #function

        const _: () = {
            fn run(name: &str, runner: &mut dyn ::benchmark::Runner) {
                #cases
            }
            ::benchmark::inventory::submit! {
                ::benchmark::Benchmark::new(
                    ::std::concat!(::std::module_path!(), "::", ::std::stringify!(#name)),
                    run,
                )
            }
        };
    })
}
