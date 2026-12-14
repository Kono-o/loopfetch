//! Built-in ASCII logos. `$1`..`$9` switch to the logo's n-th color, `$$` is a literal `$`.

/// A logo: lines with color markers, and the colors they refer to.
pub struct Logo {
   pub name: &'static str,
   /// Distro ids (os-release `ID`/`ID_LIKE`) this logo stands for.
   pub ids: &'static [&'static str],
   pub colors: &'static [&'static str],
   pub lines: &'static [&'static str],
}

pub const LOGOS: &[Logo] = &[
   Logo {
      name: "linux",
      ids: &["linux"],
      colors: &["#d0d0d0", "#f5c211"],
      lines: &[
         "$1    .--.",
         "$1   |o$2_$1o |",
         "$1   |$2:_/$1 |",
         "$1  //   \\ \\",
         "$1 (|     | )",
         "$2/'\\_   _/`\\",
         "$2\\___)=(___/",
      ],
   },
   Logo {
      name: "loop",
      ids: &[],
      colors: &["#cba6f7", "#89b4fa"],
      lines: &[
         "$1   .-~~~~-.",
         "$1  /  .--.  \\",
         "$1 |  ( $2()$1 )  |",
         "$1  \\  '--'  /",
         "$1   '-.__.-'$2~>",
      ],
   },
   Logo {
      name: "arch",
      ids: &["arch", "archarm", "artix", "garuda", "cachyos"],
      colors: &["#1793d1"],
      lines: &[
         "$1       /\\",
         "$1      /  \\",
         "$1     /\\   \\",
         "$1    /      \\",
         "$1   /   ,,   \\",
         "$1  /   |  |  -\\",
         "$1 /_-''    ''-_\\",
      ],
   },
   Logo {
      name: "debian",
      ids: &["debian", "raspbian", "devuan"],
      colors: &["#d70a53"],
      lines: &[
         "$1  _____",
         "$1 /  __ \\",
         "$1|  /    |",
         "$1|  \\___-",
         "$1-_",
         "$1  --_",
      ],
   },
   Logo {
      name: "ubuntu",
      ids: &["ubuntu", "kubuntu", "xubuntu", "lubuntu", "neon"],
      colors: &["#e95420"],
      lines: &[
         "$1         _",
         "$1     ---(_)",
         "$1 _/  ---  \\",
         "$1(_) |   |",
         "$1  \\  --- _/",
         "$1     ---(_)",
      ],
   },
   Logo {
      name: "mint",
      ids: &["linuxmint", "mint", "lmde"],
      colors: &["#87cf3e", "#f0f0f0"],
      lines: &[
         "$1 __________",
         "$1|_          \\",
         "$1  | $2| _____ $1|",
         "$1  | $2| | | | $1|",
         "$1  | $2| | | | $1|",
         "$1  | $2\\_____/ $1|",
         "$1  \\_________/",
      ],
   },
   Logo {
      name: "fedora",
      ids: &[
         "fedora",
         "nobara",
         "ultramarine",
         "rhel",
         "centos",
         "rocky",
         "almalinux",
      ],
      colors: &["#3c6eb4", "#f0f0f0"],
      lines: &[
         "$1      _____",
         "$1     /   __)$2\\",
         "$1     |  /  $2\\ \\",
         "$2  __$1_|  |_$2_/ /",
         "$2 / $1(_    _)$2_/",
         "$2/ /  $1|  |",
         "$2\\ \\$1__/  |",
         "$2 \\$1(_____/",
      ],
   },
   Logo {
      name: "manjaro",
      ids: &["manjaro", "manjaro-arm"],
      colors: &["#35bf5c"],
      lines: &[
         "$1||||||||| ||||",
         "$1||||||||| ||||",
         "$1||||      ||||",
         "$1|||| |||| ||||",
         "$1|||| |||| ||||",
         "$1|||| |||| ||||",
         "$1|||| |||| ||||",
      ],
   },
   Logo {
      name: "pop",
      ids: &["pop", "pop_os"],
      colors: &["#48b9c7", "#f0f0f0"],
      lines: &[
         "$1______",
         "$1\\   _ \\        __",
         "$1 \\ \\ \\ \\      / /",
         "$1  \\ \\_\\ \\    / /",
         "$1   \\  ___\\  /_/",
         "$1    \\ \\    $2_",
         "$1   __\\_\\__$2(_)$1_",
         "$1  (___________)",
      ],
   },
   Logo {
      name: "gentoo",
      ids: &["gentoo", "funtoo"],
      colors: &["#9f94d6", "#f0f0f0"],
      lines: &[
         "$1 _-----_",
         "$1(       \\",
         "$1\\    $20$1   \\",
         "$2 \\        )",
         "$2 /      _/",
         "$2(     _-",
         "$2\\____-",
      ],
   },
   Logo {
      name: "void",
      ids: &["void"],
      colors: &["#478061", "#2b2b2b"],
      lines: &[
         "$1    _______",
         "$1 _ \\______ -",
         "$1| \\  ___  \\ |",
         "$1| | /   \\ | |",
         "$1| | \\___/ | |",
         "$1| \\______ \\_|",
         "$1 -_______\\",
      ],
   },
   Logo {
      name: "nixos",
      ids: &["nixos", "nix"],
      colors: &["#7ebae4", "#5277c3"],
      lines: &[
         "$1  \\\\  $2\\\\ //",
         "$1 ==\\\\__$2\\\\/ //",
         "$2   //   \\\\$1//",
         "$2==//     $1//==",
         "$2 //\\\\$1___//",
         "$2// /\\\\  $1\\\\==",
         "$2  // \\\\  $1\\\\",
      ],
   },
   Logo {
      name: "opensuse",
      ids: &[
         "opensuse",
         "opensuse-tumbleweed",
         "opensuse-leap",
         "suse",
         "sles",
      ],
      colors: &["#73ba25"],
      lines: &[
         "$1  _______",
         "$1__|   __ \\",
         "$1     / .\\ \\",
         "$1     \\__/ |",
         "$1   _______|",
         "$1   \\_______",
         "$1__________/",
      ],
   },
   Logo {
      name: "endeavouros",
      ids: &["endeavouros"],
      colors: &["#ec5a43", "#7f3fbf", "#2f4fa8"],
      lines: &[
         "$1          /$2\\",
         "$1        /$2/  \\$3\\",
         "$1       /$2/    \\ $3\\",
         "$1     / $2/     _) $3)",
         "$1    /$2_/___-- $3__-",
         "$3     /____--",
      ],
   },
   Logo {
      name: "alpine",
      ids: &["alpine", "postmarketos"],
      colors: &["#0d597f"],
      lines: &[
         "$1   /\\ /\\",
         "$1  // \\  \\",
         "$1 //   \\  \\",
         "$1///    \\  \\",
         "$1//      \\  \\",
         "$1         \\",
      ],
   },
];

/// A built-in logo by name.
pub fn get(name: &str) -> Option<&'static Logo> {
   let n = name.to_lowercase();
   LOGOS
      .iter()
      .find(|l| l.name == n)
      .or_else(|| LOGOS.iter().find(|l| l.ids.contains(&n.as_str())))
}

/// Every logo name.
pub fn names() -> Vec<&'static str> {
   LOGOS.iter().map(|l| l.name).collect()
}

/// The logo for an os-release `ID` / `ID_LIKE`.
pub fn for_os(id: &str, id_like: &[String]) -> &'static str {
   std::iter::once(id)
      .chain(id_like.iter().map(String::as_str))
      .find_map(|i| LOGOS.iter().find(|l| l.ids.contains(&i)))
      .map_or("linux", |l| l.name)
}

/// One run of text in a logo line, colored by index into the logo's colors (0 = default).
#[derive(Debug, PartialEq)]
pub struct Run {
   pub color: usize,
   pub text: String,
}

/// Split a logo line at its `$n` markers. The color carries over between lines.
pub fn parse_line(line: &str, color: &mut usize) -> Vec<Run> {
   let mut runs = Vec::new();
   let mut text = String::new();
   let mut chars = line.chars().peekable();
   while let Some(c) = chars.next() {
      if c == '$' {
         match chars.peek() {
            Some('$') => {
               chars.next();
               text.push('$');
               continue;
            }
            Some(d) if d.is_ascii_digit() && *d != '0' => {
               let n = d.to_digit(10).unwrap_or(1) as usize;
               chars.next();
               if !text.is_empty() {
                  runs.push(Run {
                     color: *color,
                     text: std::mem::take(&mut text),
                  });
               }
               *color = n;
               continue;
            }
            _ => {}
         }
      }
      text.push(c);
   }
   if !text.is_empty() || runs.is_empty() {
      runs.push(Run {
         color: *color,
         text,
      });
   }
   runs
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn lookups() {
      assert_eq!(
         for_os("linuxmint", &["ubuntu".into(), "debian".into()]),
         "mint"
      );
      assert_eq!(for_os("weirdos", &["ubuntu".into()]), "ubuntu");
      assert_eq!(for_os("weirdos", &[]), "linux");
      assert!(get("Arch").is_some());
      assert_eq!(get("linuxmint").map(|l| l.name), Some("mint"));
      for l in LOGOS {
         // Every marker refers to a color the logo has.
         let mut c = 0;
         for line in l.lines {
            for r in parse_line(line, &mut c) {
               assert!(r.color <= l.colors.len(), "{} uses ${}", l.name, r.color);
            }
         }
      }
   }

   #[test]
   fn markers() {
      let mut c = 0;
      assert_eq!(
         parse_line("$1ab$2c$$d", &mut c),
         vec![
            Run {
               color: 1,
               text: "ab".into()
            },
            Run {
               color: 2,
               text: "c$d".into()
            }
         ]
      );
      assert_eq!(c, 2);
      assert_eq!(
         parse_line("plain", &mut c),
         vec![Run {
            color: 2,
            text: "plain".into()
         }]
      );
      assert_eq!(parse_line("cost $0", &mut c)[0].text, "cost $0");
   }
}
