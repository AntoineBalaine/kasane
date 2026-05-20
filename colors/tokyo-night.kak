# Tokyo Night (Night variant, pure-black background) colorscheme for Kakoune.
#
# Based on folke/tokyonight.nvim's `night` palette, with the editor
# background overridden to #000000 (pure black) and side panels kept
# fully black for consistency. Selections, cursor line, and other
# active-region highlights use the Night palette's normal bg as the
# subtle "lifted" surface so they stand out against pure black.
#
# Use with `:colorscheme tokyo-night`.
#
# Palette anchors (see folke/tokyonight.nvim/lua/tokyonight/colors/night.lua,
# with bg overrides for the pure-black variant):
#   bg              #000000   editor background (override; Night default #1a1b26)
#   bg_dark         #000000   sidebar / status bar (override; Night default #16161e)
#   bg_highlight    #1a1b26   selection / cursor line (Night's default bg becomes
#                             the "lifted" surface against pure black)
#   bg_visual       #283457   selection background (Night's default)
#   fg              #c0caf5   default text
#   fg_dark         #a9b1d6   secondary text
#   fg_gutter       #3b4261   line numbers, whitespace markers
#   comment         #565f89   comments, doc strings
#   blue            #7aa2f7   functions, identifiers
#   cyan            #7dcfff   modules, paths
#   green           #9ece6a   strings, additions
#   magenta         #bb9af7   keywords, attributes
#   orange          #ff9e64   numbers, booleans, matching pair
#   red             #f7768e   errors, builtins
#   yellow          #e0af68   warnings
#   teal            #73daca   types, refs
#   git.add         #449dab
#   git.change      #6183bb
#   git.delete      #914c54

# ----- code (syntax) faces ---------------------------------------------------
set-face global value           rgb:ff9e64
set-face global type            rgb:2ac3de
set-face global variable        rgb:c0caf5
set-face global module          rgb:7dcfff
set-face global function        rgb:7aa2f7
set-face global string          rgb:9ece6a
set-face global keyword         rgb:bb9af7
set-face global operator        rgb:89ddff
set-face global attribute       rgb:bb9af7
set-face global comment         rgb:565f89+i
set-face global documentation   rgb:565f89+i
set-face global meta            rgb:bb9af7
set-face global builtin         rgb:f7768e

# ----- markup faces ----------------------------------------------------------
set-face global title           rgb:7aa2f7+b
set-face global header          rgb:7dcfff+b
set-face global mono            rgb:9ece6a
set-face global block           rgb:9ece6a
set-face global link            rgb:7dcfff+u
set-face global bullet          rgb:bb9af7
set-face global list            rgb:c0caf5

# ----- builtin diff faces (used by kakoune's diff highlighter) --------------
set-face global DiffAdd         default,rgb:449dab
set-face global DiffDelete      default,rgb:914c54
set-face global DiffModified    default,rgb:6183bb

# ----- core UI faces ---------------------------------------------------------
set-face global Default            rgb:c0caf5,rgb:000000
set-face global PrimarySelection   rgb:c0caf5,rgb:283457+fg
set-face global SecondarySelection rgb:c0caf5,rgb:222742+fg
set-face global PrimaryCursor      rgb:000000,rgb:c0caf5+fg
set-face global PrimaryCursorEol   rgb:000000,rgb:a9b1d6+fg
set-face global SecondaryCursor    rgb:000000,rgb:a9b1d6+fg
set-face global SecondaryCursorEol rgb:000000,rgb:737aa2+fg
set-face global LineNumbers        rgb:3b4261,rgb:000000
set-face global LineNumberCursor   rgb:737aa2,rgb:1a1b26
set-face global LineNumbersWrapped rgb:3b4261,rgb:000000
set-face global MenuForeground     rgb:c0caf5,rgb:283457
set-face global MenuBackground     rgb:a9b1d6,rgb:000000
set-face global MenuInfo           rgb:565f89,rgb:000000
set-face global Information        rgb:c0caf5,rgb:000000
set-face global Error              rgb:f7768e,default
set-face global DiagnosticError    rgb:f7768e,default
set-face global DiagnosticWarning  rgb:e0af68,default
set-face global StatusLine         rgb:a9b1d6,rgb:000000
set-face global StatusLineMode     rgb:9ece6a,rgb:000000+b
set-face global StatusLineInfo     rgb:7aa2f7,rgb:000000
set-face global StatusLineValue    rgb:bb9af7,rgb:000000
set-face global StatusCursor       rgb:000000,rgb:7aa2f7
set-face global Prompt             rgb:7aa2f7,default
set-face global MatchingChar       rgb:ff9e64,default+b
set-face global Whitespace         rgb:3b4261,default
set-face global WrapMarker         rgb:3b4261,default
set-face global BufferPadding      rgb:3b4261,default
set-face global Search             rgb:000000,rgb:7aa2f7+b
