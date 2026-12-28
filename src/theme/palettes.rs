use ratatui::style::Color;

use super::Theme;

struct Palette {
    background: Color,
    elevated: Color,
    selection: Color,
    hover: Color,
    foreground: Color,
    subdued: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color,
    success: Color,
    error: Color,
    warning: Color,
    label_blue: Color,
    label_lavender: Color,
}

impl Palette {
    const fn theme(self) -> Theme {
        Theme {
            background: self.background,
            elevated: self.elevated,
            selection: self.selection,
            divider: self.hover,
            foreground: self.foreground,
            subdued: self.subdued,
            primary: self.primary,
            secondary: self.secondary,
            tertiary: self.tertiary,
            success: self.success,
            error: self.error,
            warning: self.warning,
            label_blue: self.label_blue,
            label_teal: self.tertiary,
            label_lavender: self.label_lavender,
            button: self.elevated,
            keycap: self.selection,
            hover: self.hover,
            hover_keycap: self.hover,
            hover_primary: self.primary,
            hover_secondary: self.secondary,
            hover_success: self.success,
            hover_error: self.error,
            syntax_command: self.primary,
            syntax_argument: self.secondary,
        }
    }
}

pub(super) static TERMINAL: Theme = Theme {
    keycap: Color::DarkGray,
    hover_keycap: Color::Gray,
    ..Palette {
        background: Color::Reset,
        elevated: Color::Reset,
        selection: Color::DarkGray,
        hover: Color::Reset,
        foreground: Color::Reset,
        subdued: Color::Reset,
        primary: Color::Blue,
        secondary: Color::Magenta,
        tertiary: Color::Cyan,
        success: Color::Green,
        error: Color::LightRed,
        warning: Color::Yellow,
        label_blue: Color::Blue,
        label_lavender: Color::Magenta,
    }
    .theme()
};

// https://github.com/folke/tokyonight.nvim
pub(super) static TOKYO_NIGHT: Theme = Palette {
    background: Color::Rgb(26, 27, 38),
    elevated: Color::Rgb(22, 22, 30),
    selection: Color::Rgb(41, 46, 66),
    hover: Color::Rgb(65, 72, 104),
    foreground: Color::Rgb(192, 202, 245),
    subdued: Color::Rgb(169, 177, 214),
    primary: Color::Rgb(122, 162, 247),
    secondary: Color::Rgb(187, 154, 247),
    tertiary: Color::Rgb(125, 207, 255),
    success: Color::Rgb(158, 206, 106),
    error: Color::Rgb(247, 118, 142),
    warning: Color::Rgb(224, 175, 104),
    label_blue: Color::Rgb(122, 162, 247),
    label_lavender: Color::Rgb(187, 154, 247),
}
.theme();

pub(super) static TOKYO_NIGHT_DAY: Theme = Palette {
    background: Color::Rgb(225, 226, 231),
    elevated: Color::Rgb(233, 233, 237),
    selection: Color::Rgb(208, 213, 227),
    hover: Color::Rgb(196, 200, 218),
    foreground: Color::Rgb(46, 88, 87),
    subdued: Color::Rgb(46, 88, 87),
    primary: Color::Rgb(46, 125, 233),
    secondary: Color::Rgb(120, 71, 189),
    tertiary: Color::Rgb(0, 113, 151),
    success: Color::Rgb(88, 117, 57),
    error: Color::Rgb(245, 42, 101),
    warning: Color::Rgb(140, 108, 62),
    label_blue: Color::Rgb(46, 125, 233),
    label_lavender: Color::Rgb(120, 71, 189),
}
.theme();

// https://github.com/morhetz/gruvbox
pub(super) static GRUVBOX_DARK: Theme = Palette {
    background: Color::Rgb(40, 40, 40),
    elevated: Color::Rgb(50, 48, 47),
    selection: Color::Rgb(60, 56, 54),
    hover: Color::Rgb(80, 73, 69),
    foreground: Color::Rgb(235, 219, 178),
    subdued: Color::Rgb(213, 196, 161),
    primary: Color::Rgb(215, 153, 33),
    secondary: Color::Rgb(211, 134, 155),
    tertiary: Color::Rgb(142, 192, 124),
    success: Color::Rgb(184, 187, 38),
    error: Color::Rgb(251, 73, 52),
    warning: Color::Rgb(250, 189, 47),
    label_blue: Color::Rgb(131, 165, 152),
    label_lavender: Color::Rgb(211, 134, 155),
}
.theme();

pub(super) static GRUVBOX_LIGHT: Theme = Palette {
    background: Color::Rgb(251, 241, 199),
    elevated: Color::Rgb(242, 229, 188),
    selection: Color::Rgb(235, 219, 178),
    hover: Color::Rgb(213, 196, 161),
    foreground: Color::Rgb(60, 56, 54),
    subdued: Color::Rgb(80, 73, 69),
    primary: Color::Rgb(7, 102, 120),
    secondary: Color::Rgb(143, 63, 113),
    tertiary: Color::Rgb(66, 123, 88),
    success: Color::Rgb(121, 116, 14),
    error: Color::Rgb(157, 0, 6),
    warning: Color::Rgb(181, 118, 20),
    label_blue: Color::Rgb(7, 102, 120),
    label_lavender: Color::Rgb(143, 63, 113),
}
.theme();

// https://github.com/atom/one-dark-syntax
pub(super) static ONE_DARK: Theme = Palette {
    background: Color::Rgb(40, 44, 52),
    elevated: Color::Rgb(33, 37, 43),
    selection: Color::Rgb(50, 56, 68),
    hover: Color::Rgb(62, 68, 81),
    foreground: Color::Rgb(171, 178, 191),
    subdued: Color::Rgb(171, 178, 191),
    primary: Color::Rgb(97, 175, 239),
    secondary: Color::Rgb(198, 120, 221),
    tertiary: Color::Rgb(86, 182, 194),
    success: Color::Rgb(152, 195, 121),
    error: Color::Rgb(224, 108, 117),
    warning: Color::Rgb(229, 192, 123),
    label_blue: Color::Rgb(97, 175, 239),
    label_lavender: Color::Rgb(198, 120, 221),
}
.theme();

// https://github.com/atom/one-light-syntax
pub(super) static ONE_LIGHT: Theme = Palette {
    background: Color::Rgb(250, 250, 250),
    elevated: Color::Rgb(240, 240, 241),
    selection: Color::Rgb(229, 229, 230),
    hover: Color::Rgb(216, 219, 226),
    foreground: Color::Rgb(56, 58, 66),
    subdued: Color::Rgb(105, 108, 119),
    primary: Color::Rgb(64, 120, 242),
    secondary: Color::Rgb(166, 38, 164),
    tertiary: Color::Rgb(1, 132, 188),
    success: Color::Rgb(80, 161, 79),
    error: Color::Rgb(228, 86, 73),
    warning: Color::Rgb(193, 132, 1),
    label_blue: Color::Rgb(64, 120, 242),
    label_lavender: Color::Rgb(166, 38, 164),
}
.theme();

// https://ethanschoonover.com/solarized/
pub(super) static SOLARIZED_DARK: Theme = Theme {
    button: Color::Rgb(0, 43, 54),
    keycap: Color::Rgb(147, 161, 161),
    hover_keycap: Color::Rgb(238, 232, 213),
    ..Palette {
        background: Color::Rgb(0, 43, 54),
        elevated: Color::Rgb(7, 54, 66),
        selection: Color::Rgb(7, 54, 66),
        hover: Color::Rgb(7, 54, 66),
        foreground: Color::Rgb(147, 161, 161),
        subdued: Color::Rgb(147, 161, 161),
        primary: Color::Rgb(38, 139, 210),
        secondary: Color::Rgb(108, 113, 196),
        tertiary: Color::Rgb(42, 161, 152),
        success: Color::Rgb(133, 153, 0),
        error: Color::Rgb(220, 50, 47),
        warning: Color::Rgb(181, 137, 0),
        label_blue: Color::Rgb(38, 139, 210),
        label_lavender: Color::Rgb(108, 113, 196),
    }
    .theme()
};

pub(super) static SOLARIZED_LIGHT: Theme = Theme {
    button: Color::Rgb(253, 246, 227),
    keycap: Color::Rgb(88, 110, 117),
    hover_keycap: Color::Rgb(7, 54, 66),
    ..Palette {
        background: Color::Rgb(253, 246, 227),
        elevated: Color::Rgb(238, 232, 213),
        selection: Color::Rgb(238, 232, 213),
        hover: Color::Rgb(238, 232, 213),
        foreground: Color::Rgb(7, 54, 66),
        subdued: Color::Rgb(7, 54, 66),
        primary: Color::Rgb(38, 139, 210),
        secondary: Color::Rgb(108, 113, 196),
        tertiary: Color::Rgb(42, 161, 152),
        success: Color::Rgb(133, 153, 0),
        error: Color::Rgb(220, 50, 47),
        warning: Color::Rgb(181, 137, 0),
        label_blue: Color::Rgb(38, 139, 210),
        label_lavender: Color::Rgb(108, 113, 196),
    }
    .theme()
};

// https://github.com/rebelot/kanagawa.nvim
pub(super) static KANAGAWA_WAVE: Theme = Palette {
    background: Color::Rgb(31, 31, 40),
    elevated: Color::Rgb(42, 42, 55),
    selection: Color::Rgb(54, 54, 70),
    hover: Color::Rgb(84, 84, 109),
    foreground: Color::Rgb(220, 215, 186),
    subdued: Color::Rgb(200, 192, 147),
    primary: Color::Rgb(126, 156, 216),
    secondary: Color::Rgb(149, 127, 184),
    tertiary: Color::Rgb(122, 168, 159),
    success: Color::Rgb(152, 187, 108),
    error: Color::Rgb(195, 64, 67),
    warning: Color::Rgb(230, 195, 132),
    label_blue: Color::Rgb(126, 156, 216),
    label_lavender: Color::Rgb(149, 127, 184),
}
.theme();

pub(super) static KANAGAWA_LOTUS: Theme = Palette {
    background: Color::Rgb(242, 236, 188),
    elevated: Color::Rgb(231, 219, 160),
    selection: Color::Rgb(220, 213, 172),
    hover: Color::Rgb(213, 206, 163),
    foreground: Color::Rgb(67, 67, 108),
    subdued: Color::Rgb(84, 84, 100),
    primary: Color::Rgb(77, 105, 155),
    secondary: Color::Rgb(98, 76, 131),
    tertiary: Color::Rgb(89, 123, 117),
    success: Color::Rgb(111, 137, 78),
    error: Color::Rgb(200, 64, 83),
    warning: Color::Rgb(119, 113, 63),
    label_blue: Color::Rgb(77, 105, 155),
    label_lavender: Color::Rgb(98, 76, 131),
}
.theme();

// https://rosepinetheme.com/palette/
pub(super) static ROSE_PINE: Theme = Palette {
    background: Color::Rgb(25, 23, 36),
    elevated: Color::Rgb(31, 29, 46),
    selection: Color::Rgb(38, 35, 58),
    hover: Color::Rgb(64, 61, 82),
    foreground: Color::Rgb(224, 222, 244),
    subdued: Color::Rgb(144, 140, 170),
    primary: Color::Rgb(196, 167, 231),
    secondary: Color::Rgb(235, 188, 186),
    tertiary: Color::Rgb(156, 207, 216),
    success: Color::Rgb(49, 116, 143),
    error: Color::Rgb(235, 111, 146),
    warning: Color::Rgb(246, 193, 119),
    label_blue: Color::Rgb(49, 116, 143),
    label_lavender: Color::Rgb(196, 167, 231),
}
.theme();

pub(super) static ROSE_PINE_DAWN: Theme = Palette {
    background: Color::Rgb(250, 244, 237),
    elevated: Color::Rgb(255, 250, 243),
    selection: Color::Rgb(242, 233, 225),
    hover: Color::Rgb(223, 218, 217),
    foreground: Color::Rgb(87, 82, 121),
    subdued: Color::Rgb(87, 82, 121),
    primary: Color::Rgb(144, 122, 169),
    secondary: Color::Rgb(215, 130, 126),
    tertiary: Color::Rgb(86, 148, 159),
    success: Color::Rgb(40, 105, 131),
    error: Color::Rgb(180, 99, 122),
    warning: Color::Rgb(234, 157, 52),
    label_blue: Color::Rgb(40, 105, 131),
    label_lavender: Color::Rgb(144, 122, 169),
}
.theme();

// Vesper accents and its Ghostty port's lavender.
// https://github.com/raunofreiberg/vesper
pub(super) static VESPER: Theme = Palette {
    background: Color::Rgb(16, 16, 16),
    elevated: Color::Rgb(22, 22, 22),
    selection: Color::Rgb(35, 35, 35),
    hover: Color::Rgb(40, 40, 40),
    foreground: Color::Rgb(255, 255, 255),
    subdued: Color::Rgb(160, 160, 160),
    primary: Color::Rgb(255, 199, 153),
    secondary: Color::Rgb(172, 161, 207),
    tertiary: Color::Rgb(153, 255, 228),
    success: Color::Rgb(153, 255, 228),
    error: Color::Rgb(255, 128, 128),
    warning: Color::Rgb(255, 199, 153),
    label_blue: Color::Rgb(101, 115, 126),
    label_lavender: Color::Rgb(172, 161, 207),
}
.theme();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_assigns_control_and_syntax_colors_by_role() {
        let theme = Palette {
            background: Color::Black,
            elevated: Color::DarkGray,
            selection: Color::Gray,
            hover: Color::LightYellow,
            foreground: Color::White,
            subdued: Color::LightCyan,
            primary: Color::Blue,
            secondary: Color::Magenta,
            tertiary: Color::Cyan,
            success: Color::Green,
            error: Color::Red,
            warning: Color::Yellow,
            label_blue: Color::LightBlue,
            label_lavender: Color::LightMagenta,
        }
        .theme();

        assert_eq!(theme.button, Color::DarkGray);
        assert_eq!(theme.keycap, Color::Gray);
        assert_eq!(theme.divider, Color::LightYellow);
        assert_eq!(theme.hover_keycap, Color::LightYellow);

        assert_eq!(theme.hover_primary, Color::Blue);
        assert_eq!(theme.hover_secondary, Color::Magenta);
        assert_eq!(theme.hover_success, Color::Green);
        assert_eq!(theme.hover_error, Color::Red);

        assert_eq!(theme.label_teal, Color::Cyan);
        assert_eq!(theme.syntax_command, Color::Blue);
        assert_eq!(theme.syntax_argument, Color::Magenta);
    }
}
