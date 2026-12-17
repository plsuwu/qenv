# Qenv

**Q**uick **env**ironment variable handling intended to simplify the reading, declaration, and parsing of `.env` files in a Rust project. This crate has been iterated upon incrementally through various projects over the course of a couple of years; given that I am yet to find a crate that does `.env` parsing how I want it to, I figure this may be of use to someone else. 

This documentation isn't totally exhaustive, but this is more or less everything you should need to know.

Finally, though I will try to avoid making insane breaking changes, I also don't want to make any promises around API stability at present.

# Usage

In your `Cargo.toml`, add this repository as a `git` dependency, i.e.:

```toml
[dependencies]
qenv = { git = "https://github.com/plsuwu/qenv" }
```

Call library functions via the `qenv` module:

```rust
// variable declaration
qenv::env_vars! {
    ClientId => client_id,
}

// reading it back
let id = qenv::var!(Var::ClientId).unwrap();
```

Each `env_vars!` invocation registers its keys at link time using [`linkme`](https://docs.rs/linkme/latest/linkme/), so `qenv::declared()` (and `Env::missing()`) can list every declared variable across a workspace despite variable declarations potentially being split across a number of crates.

# Defining variables

Each variant is given by `Variant => field_name`, which declares the variable `FIELD_NAME`. Values are read with `get_var` (or `var!`), from the closest `.env` file (searching up from the current directory), with the process's existing environment taking precedence over `.env` contents.

Field names are converted to uppercase (i.e. `snake_case` variants give corresponding `SCREAMING_SNAKE_CASE` keys). Additionally, passing a string (like `Variant => "field_name"`) indicates that key is to be retrieved exactly as written without further transformation; an `r#` prefix can be used to specify an environment key that is reserved while still converting to uppercase (e.g. `r#type` gives `TYPE` key).

For the sake of simplicity, the `env_vars!` macro can be invoked "bare" or with a more detailed enum. In both cases, the macro is defining a new `enum` under the hood; a bare invocation simply provides faster setup in exchange for less control, but it can only be invoked once per module in this way (a combination of bare and detailed will work fine, however).
## Bare invocation

Given a `.env` file with the following contents:

```env
API_TOKEN=sk-aaaa-example-token-0000    # a string value
REQUEST_TIMEOUT_MS=30                   # an integer value
TYPE=oauth                              # reserved Rust keyword
https_proxy=https://127.0.0.1:8899      # lowercase key
```

These key/value pairs can be mapped to a default `Var` enum like so:

```rust
qenv::env_vars! {
    ApiToken => api_token, 
    Timeout => request_timeout_ms, // variant names don't need to match the key
    Kind => r#type,
    Proxy => "https_proxy",
}

// callable from the `Var` enum:
assert_eq!(Var::Timeout.key(), "REQUEST_TIMEOUT_MS");
assert_eq!(Var::KEYS, ["API_TOKEN", "REQUEST_TIMEOUT_MS", "TYPE", "https_proxy"]);
```

## Detailed invocation

More specific information about the enum being created can be provided in the `env_vars!` macro. 

This provides a means to separate the contents of a single `.env` out into multiple enums, as well as a way to side-step the "one `env_vars!` invocation per module" limitation:

```rust
qenv::env_vars! {
    /// A doc comment about `ClientVar` enum
    pub(crate) enum ClientVar {
        /// A another doc comment about the `ClientId` variant
        ClientId => client_id,
        Kind => r#type,
        Proxy => "https_proxy",
    }
}

// naming the enum allows more than one per module (can also be combined with bare invocation)
qenv::env_vars! {
    enum DbVar {
        Url => database_url
    }
}

assert_eq!(ClientVar::KEYS, ["CLIENT_ID", "TYPE", "https_proxy"]);
assert_eq!(ClientVar::ClientId.to_string(), "CLIENT_ID");
assert_eq!(DbVar::Url.key(), "DATABASE_URL");
```

## Retrieving variables

After declaring environment variables,  the value is read back using the `get_var` function (or the `var!` macro) which returns a `Result<&'static str, EnvError>` - where the `&str` is the associated value:

```rust
qenv::env_vars! {
    ClientId => client_id,
}

qenv::env_vars! {
    enum DbVar {
        Url => database_url
    }
}

let db_url = qenv::get_var(DbVar::Url).unwrap();
let client_id = qenv::var!(Var::ClientId).unwrap();

// ...
```

## Limitations

The enum derives `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq` and `Hash`, and implements `Display` (as its key) and `EnvVar`; attempting to derive/implement any of these will result in a compiler error.

Attributes on a variant are only applied to the variant itself, so something that might remove it - like feature gating with `#[cfg]`, for example - isn't supported.

An explicit key must be non-empty and can't contain `=` or NUL, which is checked at compile time. 

The `.env` parser only accepts keys in the form `[A-Za-z0-9_.]` (and not starting with a digit), so any other key can only be set in the process environment.
