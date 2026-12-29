//! Cursor implementation for the parser.
mod buffered_lexer;

use crate::{
    Error,
    lexer::{InputElement, Lexer, Token, TokenKind},
    parser::{MAX_HEIGHT, OrAbrupt, ParseResult, STACK_PER_LEVEL, STACK_PER_LINK},
    source::ReadChar,
};
use boa_ast::{LinearPosition, PositionGroup, Punctuator, Spanned};
use boa_interner::Interner;
use buffered_lexer::BufferedLexer;

/// The result of a peek for a semicolon.
#[derive(Debug)]
pub(super) enum SemicolonResult<'s> {
    Found(Option<&'s Token>),
    NotFound(&'s Token),
}

/// HIWAVE PATCH (expression-depth): the productions that recurse. All but `Own` pass through each other on the way to one
/// operand, and count as a level only when they nest within themselves (`- - 1`, `new new f`, `1 ** 1 ** 1`, `if (a) if (b)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Level {
    Own = 0,
    Statement = 1,
    Unary = 2,
    Member = 4,
    Exponentiation = 8,
}

/// What [`Cursor::enter`] put aside.
#[derive(Debug)]
#[must_use]
pub(super) struct Before {
    height: usize,
    within: u8,
}

/// Token cursor.
///
/// This internal structure gives basic testable operations to the parser.
#[derive(Debug)]
pub(super) struct Cursor<R> {
    buffered_lexer: BufferedLexer<R>,

    /// Tracks if the cursor is in a arrow function declaration.
    arrow: bool,

    /// Indicate if the cursor is used in `JSON.parse`.
    json_parse: bool,

    /// A unique identifier for each parser instance.
    /// This is used to generate unique identifiers tagged template literals.
    identifier: u32,

    /// Tracks the number of tagged templates that are currently being parsed.
    tagged_templates_count: u32,

    /// Where the native stack stood when this cursor was made (HIWAVE PATCH, native recursion).
    stack_origin: usize,

    /// HIWAVE PATCH (parse-stack-budget): the caller's budget, in place of the probe's or the default.
    stack_budget: Option<usize>,

    /// HIWAVE PATCH (expression-depth): see [`Self::enter`].
    height: usize,
    max_height: usize,
    /// The levels, by [`Level`], passed since the last `Level::Own`.
    within: u8,
}

impl<R> Cursor<R>
where
    R: ReadChar,
{
    /// Creates a new cursor with the given reader.
    pub(super) fn new(reader: R) -> Self {
        let stack_origin = crate::stack_addr();
        Self {
            buffered_lexer: Lexer::new(reader).into(),
            arrow: false,
            json_parse: false,
            identifier: 0,
            tagged_templates_count: 0,
            stack_origin,
            stack_budget: None,
            height: 0,
            max_height: crate::stack_budget(stack_origin).min(MAX_HEIGHT),
            within: 0,
        }
    }

    /// HIWAVE PATCH (parse-stack-budget): see `Parser::set_stack_budget`.
    pub(super) const fn set_stack_budget(&mut self, bytes: usize) {
        self.stack_budget = Some(bytes);
        // The bound on an expression's depth follows the same budget (expression-depth).
        self.max_height = if bytes < MAX_HEIGHT { bytes } else { MAX_HEIGHT };
    }

    /// HIWAVE PATCH (native recursion): fails once the parse has recursed too deep for the native
    /// stack, as V8 does with a RangeError, instead of overflowing it.
    #[inline]
    pub(super) fn check_depth(&self) -> ParseResult<()> {
        let over = match self.stack_budget {
            Some(bytes) => self.stack_origin.saturating_sub(crate::stack_addr()) > bytes,
            None => crate::over_stack_budget(self.stack_origin),
        };
        if over {
            return Err(Error::stack_overflow());
        }
        Ok(())
    }

    /// HIWAVE PATCH (expression-depth): one bound for total expression depth. `height` is the most native stack that a
    /// recursive pass over any tree finished so far may use, by [`STACK_PER_LINK`] and [`STACK_PER_LEVEL`]. A production
    /// that nests starts from none and then adds to the highest tree under it, so trees side by side do not add up.
    ///
    /// `enter` and `leave` stand around the productions that recurse: `leave` counts a level.
    #[inline]
    pub(super) fn enter(&mut self) -> ParseResult<Before> {
        self.check_depth()?;
        Ok(Before {
            height: std::mem::take(&mut self.height),
            within: std::mem::take(&mut self.within),
        })
    }

    #[inline]
    pub(super) fn leave(&mut self, before: Before, level: Level) -> ParseResult<()> {
        let bit = level as u8;
        // Parsing `1` passes through all of these productions, `(1)` twice; that is one level more, not four.
        if level == Level::Own || self.within & bit != 0 {
            self.height += STACK_PER_LEVEL;
            self.check_height()?;
        }
        self.within = if level == Level::Own { before.within } else { before.within | self.within | bit };
        self.height = self.height.max(before.height);
        Ok(())
    }

    /// As `enter`, for a production that builds a left-nested chain (`1+1+...`, `a.b...`, `f()()...`) in a loop.
    #[inline]
    pub(super) fn begin_chain(&mut self) -> usize {
        std::mem::take(&mut self.height)
    }

    /// Ends the production that [`Self::begin_chain`] began and that returned `before`.
    #[inline]
    pub(super) fn end_chain(&mut self, before: usize) {
        self.height = self.height.max(before);
    }

    /// Adds a link on top of a chain of height `left` and of what was parsed since `left` was taken.
    #[inline]
    pub(super) fn link(&mut self, left: usize) -> ParseResult<()> {
        self.height = self.height.max(left) + STACK_PER_LINK;
        self.check_height()
    }

    #[inline]
    fn check_height(&self) -> ParseResult<()> {
        if self.height > self.max_height {
            return Err(Error::stack_overflow());
        }
        Ok(())
    }

    /// Sets the goal symbol of the cursor to `Module`.
    pub(super) fn set_module(&mut self) {
        self.buffered_lexer.set_module(true);
    }

    /// Returns `true` if the cursor is currently parsing a `Module`.
    pub(super) const fn module(&self) -> bool {
        self.buffered_lexer.module()
    }

    pub(super) fn set_goal(&mut self, elm: InputElement) {
        self.buffered_lexer.set_goal(elm);
    }

    /// Lexes the next tokens as a regex assuming that the starting '/' has already been consumed.
    /// If `init_with_eq` is `true`, then assuming that the starting '/=' has already been consumed.
    pub(super) fn lex_regex(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
        init_with_eq: bool,
    ) -> ParseResult<Token> {
        self.buffered_lexer.lex_regex(start, interner, init_with_eq)
    }

    pub(super) fn lex_template(
        &mut self,
        start: PositionGroup,
        interner: &mut Interner,
    ) -> ParseResult<Token> {
        self.buffered_lexer.lex_template(start, interner)
    }

    /// Advances the cursor and returns the next token.
    pub(super) fn next(&mut self, interner: &mut Interner) -> ParseResult<Option<Token>> {
        self.buffered_lexer.next(true, interner)
    }

    /// Advances the cursor without returning the next token.
    ///
    /// # Panics
    ///
    /// This function will panic if there is no further token in the cursor.
    #[track_caller]
    pub(super) fn advance(&mut self, interner: &mut Interner) {
        self.next(interner)
            .expect("tried to advance cursor, but the buffer was empty");
    }

    /// Peeks a future token, without consuming it or advancing the cursor.
    /// This peeking **skips** line terminators.
    ///
    /// You can skip some tokens with the `skip_n` option.
    pub(super) fn peek(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        self.buffered_lexer.peek(skip_n, true, interner)
    }

    /// Peeks a future token, without consuming it or advancing the cursor.
    /// This peeking **does not skips** line terminators.
    ///
    /// You can skip some tokens with the `skip_n` option.
    pub(super) fn peek_no_skip_line_term(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<&Token>> {
        self.buffered_lexer.peek(skip_n, false, interner)
    }

    /// Gets the current strict mode for the cursor.
    pub(super) const fn strict(&self) -> bool {
        self.buffered_lexer.strict()
    }

    pub(super) fn start_at(&mut self, pos: boa_ast::Position, linear: usize, skip_columns: u32) {
        self.buffered_lexer.start_at(pos, linear, skip_columns);
    }

    /// HIWAVE PATCH (lazy-reparse): from now on, note where functions start.
    pub(super) fn set_record_function_starts(&mut self) {
        self.buffered_lexer.set_record_function_starts();
    }

    /// HIWAVE PATCH (lazy-reparse): notes where a function that can be parsed again from its text starts.
    pub(super) fn record_function_start(&mut self, linear: LinearPosition, pos: boa_ast::Position) {
        self.buffered_lexer.record_function_start(linear, pos);
    }

    /// HIWAVE PATCH (regexp-by-caller): see `Parser::set_regexp_by_caller`.
    pub(super) fn set_regexp_by_caller(&mut self) {
        self.buffered_lexer.set_regexp_by_caller();
    }

    /// Sets the strict mode to strict or non-strict.
    pub(super) fn set_strict(&mut self, strict: bool) {
        self.buffered_lexer.set_strict(strict);
    }

    /// Returns if the cursor is currently in an arrow function declaration.
    pub(super) const fn arrow(&self) -> bool {
        self.arrow
    }

    /// Set if the cursor is currently in a arrow function declaration.
    pub(super) fn set_arrow(&mut self, arrow: bool) {
        self.arrow = arrow;
    }

    /// Returns if the cursor is currently used in `JSON.parse`.
    pub(super) const fn json_parse(&self) -> bool {
        self.json_parse
    }

    /// Set if the cursor is currently used in `JSON.parse`.
    pub(super) fn set_json_parse(&mut self, json_parse: bool) {
        self.json_parse = json_parse;
    }

    /// Set the identifier of the cursor.
    #[inline]
    pub(super) fn set_identifier(&mut self, identifier: u32) {
        self.identifier = identifier;
    }

    /// Get the identifier for a tagged template.
    #[inline]
    pub(super) fn tagged_template_identifier(&mut self) -> u64 {
        self.tagged_templates_count += 1;

        let identifier = u64::from(self.identifier);
        let count = u64::from(self.tagged_templates_count);

        (count << 32) | identifier
    }

    /// Returns an error if the next token is not of kind `kind`.
    pub(super) fn expect<K>(
        &mut self,
        kind: K,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<Token>
    where
        K: Into<TokenKind>,
    {
        let next_token = self.next(interner).or_abrupt()?;
        let kind = kind.into();

        if next_token.kind() == &kind {
            Ok(next_token)
        } else {
            Err(Error::expected(
                [kind.to_string(interner)],
                next_token.to_string(interner),
                next_token.span(),
                context,
            ))
        }
    }

    /// It will peek for the next token, to see if it's a semicolon.
    ///
    /// It will automatically insert a semicolon if needed, as specified in the [spec][spec].
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-automatic-semicolon-insertion
    pub(super) fn peek_semicolon(
        &mut self,
        interner: &mut Interner,
    ) -> ParseResult<SemicolonResult<'_>> {
        self.peek_no_skip_line_term(0, interner)?
            .map_or(Ok(SemicolonResult::Found(None)), |tk| match tk.kind() {
                TokenKind::Punctuator(Punctuator::Semicolon | Punctuator::CloseBlock)
                | TokenKind::LineTerminator => Ok(SemicolonResult::Found(Some(tk))),
                _ => Ok(SemicolonResult::NotFound(tk)),
            })
    }

    /// Consumes the next token if it is a semicolon, or returns a `Error` if it's not.
    ///
    /// It will automatically insert a semicolon if needed, as specified in the [spec][spec].
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-automatic-semicolon-insertion
    pub(super) fn expect_semicolon(
        &mut self,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<()> {
        match self.peek_semicolon(interner)? {
            SemicolonResult::Found(Some(tk)) => match *tk.kind() {
                TokenKind::Punctuator(Punctuator::Semicolon) | TokenKind::LineTerminator => {
                    let _next = self.buffered_lexer.next(false, interner)?;
                    Ok(())
                }
                _ => Ok(()),
            },
            SemicolonResult::Found(None) => Ok(()),
            SemicolonResult::NotFound(tk) => Err(Error::expected(
                [";".to_owned()],
                tk.to_string(interner),
                tk.span(),
                context,
            )),
        }
    }

    /// It will make sure that the peeked token (skipping n tokens) is not a line terminator.
    ///
    /// It expects that the token stream does not end here.
    ///
    /// This is just syntactic sugar for a `.peek(skip_n)` call followed by a check that the result
    /// is not a line terminator or `None`.
    pub(super) fn peek_expect_no_lineterminator(
        &mut self,
        skip_n: usize,
        context: &'static str,
        interner: &mut Interner,
    ) -> ParseResult<&Token> {
        let tok = self.peek_no_skip_line_term(skip_n, interner).or_abrupt()?;

        if tok.kind() == &TokenKind::LineTerminator {
            Err(Error::unexpected(
                tok.to_string(interner),
                tok.span(),
                context,
            ))
        } else {
            Ok(tok)
        }
    }

    /// Check if the peeked token is a line terminator.
    pub(super) fn peek_is_line_terminator(
        &mut self,
        skip_n: usize,
        interner: &mut Interner,
    ) -> ParseResult<Option<bool>> {
        self.peek_no_skip_line_term(skip_n, interner)?
            .map_or(Ok(None), |t| {
                Ok(Some(t.kind() == &TokenKind::LineTerminator))
            })
    }

    /// Advance the cursor to the next token and retrieve it, only if it's of `kind` type.
    ///
    /// When the next token is a `kind` token, get the token, otherwise return `None`.
    ///
    /// No next token also returns None.
    pub(super) fn next_if<K>(
        &mut self,
        kind: K,
        interner: &mut Interner,
    ) -> ParseResult<Option<Token>>
    where
        K: Into<TokenKind>,
    {
        if let Some(token) = self.peek(0, interner)?
            && token.kind() == &kind.into()
        {
            self.next(interner)
        } else {
            Ok(None)
        }
    }

    /// Gets current linear position in the source code.
    #[inline]
    pub(super) fn linear_pos(&self) -> LinearPosition {
        self.buffered_lexer.linear_pos()
    }

    pub(super) fn take_source(&mut self) -> boa_ast::SourceText {
        self.buffered_lexer.take_source()
    }
}
