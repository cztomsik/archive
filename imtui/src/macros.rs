//! The `ui!` macro: a declarative, HTML-ish way to describe a frame.
//!
//! `ui! { builder; ... }` is a list of items written against the current
//! container; the first item names the [`crate::Builder`] the block renders
//! into (conventionally the `ui` from [`crate::Event::Render`]).
//! `widget(args)` calls that method; `widget(args) { ... }` requires an
//! `Option`-returning (builder) widget and re-binds the name to its child
//! builder for the block; `widget(args) => stmt` (or
//! `if widget(args) { ... }`) runs `stmt` when a bool widget returns true.
//! Raw Rust passes through unchanged (`let ...;`, any `expr;` statement,
//! control-flow blocks — keep the trailing `;` when more items follow;
//! `do expr;` for bare calls that would parse as widget names). Semicolons
//! between items are optional.
//!
//! ```ignore
//! ui! {
//!     ui;
//!     stack(-1) {
//!         label("Counter: 3");
//!         button("Increment") => counter += 1;
//!     }
//! }
//! ```

/// Describe one frame declaratively against a `Builder` (see module docs).
#[macro_export]
macro_rules! ui {
    // --- entry: `ui! { builder; items }` -------------------------------------
    // The builder name ($b) is threaded through every item arm and re-bound
    // by containers, so `ui` always means "the innermost container".
    ($b:ident ; $( $t:tt )* ) => {
        ui! { @ $b $( $t )* }
    };

    // --- base case --------------------------------------------------------------
    (@ $cur:ident) => {};

    // --- stray semicolon (items may be separated by `;`) ------------------------
    (@ $cur:ident ; $( $rest:tt )* ) => {
        ui! { @ $cur $( $rest )* }
    };

    // --- `if widget(args) { ... } else { ... }` — same-scope conditional --------
    (
        @ $cur:ident if $id:ident ( $($a:tt)* ) { $($c:tt)* } else { $($e:tt)* }
        $( $rest:tt )*
    ) => {
        if $cur.$id ( $($a)* ) {
            ui! { @ $cur $( $c )* }
        } else {
            ui! { @ $cur $( $e )* }
        }
        ui! { @ $cur $( $rest )* }
    };
    // --- `if widget(args) { ... }` — same-scope conditional ----------------------
    (
        @ $cur:ident if $id:ident ( $($a:tt)* ) { $($c:tt)* }
        $( $rest:tt )*
    ) => {
        if $cur.$id ( $($a)* ) {
            ui! { @ $cur $( $c )* }
        }
        ui! { @ $cur $( $rest )* }
    };

    // --- raw control flow that may be followed by `(` (guarding the container
    // arm). Only the single-tt-head forms match here; other shapes fall
    // through to the raw `expr;` arm (which needs the trailing `;`, like all
    // raw statements). Bodies are raw Rust — nest `ui!` for items inside. -----
    (@ $cur:ident try $e:expr ; $( $rest:tt )*) => {
        try $e ;
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident if $c:tt { $($b:tt)* } else { $($e:tt)* } $( $rest:tt )*) => {
        if $c { $($b)* } else { $($e)* }
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident if $c:tt { $($b:tt)* } $( $rest:tt )*) => {
        if $c { $($b)* }
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident while $c:tt { $($b:tt)* } $( $rest:tt )*) => {
        while $c { $($b)* }
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident match $c:tt { $($arms:tt)* } $( $rest:tt )*) => {
        match $c { $($arms)* }
        ui! { @ $cur $( $rest )* }
    };

    // --- `widget(args) { ... }` — container; re-binds the name for the body -----
    (
        @ $cur:ident $id:ident ( $($a:tt)* ) { $($b:tt)* }
        $( $rest:tt )*
    ) => {
        if let Some (mut $cur) = $cur.$id ( $($a)* ) {
            ui! { @ $cur $( $b )* }
        }
        ui! { @ $cur $( $rest )* }
    };

    // --- `widget(args) => { ... }` — handler; block parsed as items -------------
    (
        @ $cur:ident $id:ident ( $($a:tt)* ) => { $($h:tt)* }
        $( $rest:tt )*
    ) => {
        if $cur.$id ( $($a)* ) {
            ui! { @ $cur $( $h )* }
        }
        ui! { @ $cur $( $rest )* }
    };

    // --- `widget(args) => expr;` — handler; single raw statement ----------------
    (
        @ $cur:ident $id:ident ( $($a:tt)* ) => $h:expr ;
        $( $rest:tt )*
    ) => {
        if $cur.$id ( $($a)* ) { $h ; }
        ui! { @ $cur $( $rest )* }
    };
    // ... or as the last item, without a semicolon.
    (
        @ $cur:ident $id:ident ( $($a:tt)* ) => $h:expr
    ) => {
        if $cur.$id ( $($a)* ) { $h ; }
    };

    // --- `widget(args)` — leaf widget ---------------------------------------------
    (
        @ $cur:ident $id:ident ( $($a:tt)* )
        $( $rest:tt )*
    ) => {
        $cur.$id ( $($a)* ) ;
        ui! { @ $cur $( $rest )* }
    };

    // --- `"text"` — plain text child ------------------------------------------------
    (
        @ $cur:ident $s:literal
        $( $rest:tt )*
    ) => {
        $cur.text ( $s ) ;
        ui! { @ $cur $( $rest )* }
    };

    // --- `do` — raw Rust (bare helper calls, compound statements) ------------------
    (@ $cur:ident do $b:block $( $rest:tt )*) => {
        $b
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident do $e:expr ; $( $rest:tt )*) => {
        $e ;
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident do $e:expr) => {
        $e ;
    };

    // --- `let ... = ...;` — raw binding ------------------------------------------------
    (@ $cur:ident let $pat:pat = $e:expr ; $( $rest:tt )*) => {
        let $pat = $e ;
        ui! { @ $cur $( $rest )* }
    };

    // --- any other expression statement / last expression ------------------------------
    (@ $cur:ident $e:expr ; $( $rest:tt )*) => {
        $e ;
        ui! { @ $cur $( $rest )* }
    };
    (@ $cur:ident $e:expr) => {
        $e ;
    };
}
