#!/usr/bin/perl
# Turns format!("… French … {x} …", a) into tf("… {} …", &[&…]) so the sentence can be translated.
# usage: perl scripts/i18n-format.pl <import path, e.g. studio_ui::i18n::tf> <files…>
# Only templates with French words are touched; {{, }} and indexed holes ({0}) are left alone.
use strict; use warnings; use utf8;
binmode STDOUT, ':utf8';
my $import = shift or die "usage: i18n-format.pl <import> <files>\n";
my $french = qr/[éèàêçùûâîô]|\b(?:de|du|des|le|la|les|sur|avec|et|un|une|en|au|aux|pour|par|dans|ou|est|sont|appliqué|copié|ajouté|supprimé|enregistré)\b/i;

# Splits "a, b(c, d), "x, y"" at top-level commas.
sub split_args {
  my ($s) = @_;
  my @out;
  my ($cur, $depth, $in_str, $esc) = ('', 0, 0, 0);
  for my $ch (split //, $s) {
    if ($in_str) {
      $cur .= $ch;
      if ($esc) { $esc = 0 } elsif ($ch eq '\\') { $esc = 1 } elsif ($ch eq '"') { $in_str = 0 }
      next;
    }
    if ($ch eq '"') { $in_str = 1; $cur .= $ch; next }
    if ($ch =~ /[(\[{]/) { $depth++ } elsif ($ch =~ /[)\]}]/) { $depth-- }
    if ($ch eq ',' && $depth == 0) { push @out, $cur; $cur = ''; next }
    $cur .= $ch;
  }
  push @out, $cur if $cur =~ /\S/;
  s/^\s+|\s+$//g for @out;
  return @out;
}

my $total = 0;
for my $f (@ARGV) {
  open my $in, '<:utf8', $f or die "$f: $!"; local $/; my $s = <$in>; close $in;
  my $n = 0;
  my $out = '';
  while ($s =~ /\bformat!\(/g) {
    my $start = $-[0];
    my $open = $+[0];
    # find the matching close paren, string-aware
    my ($i, $depth, $in_str, $esc) = ($open, 1, 0, 0);
    for (; $i < length $s; $i++) {
      my $ch = substr($s, $i, 1);
      if ($in_str) { if ($esc) { $esc = 0 } elsif ($ch eq '\\') { $esc = 1 } elsif ($ch eq '"') { $in_str = 0 } next }
      if ($ch eq '"') { $in_str = 1; next }
      if ($ch eq '(') { $depth++ } elsif ($ch eq ')') { last if --$depth == 0 }
    }
    my $inner = substr($s, $open, $i - $open);
    next unless $inner =~ /^\s*"((?:[^"\\]|\\.)*)"\s*(?:,(.*))?$/s;
    my ($tpl, $rest) = ($1, $2 // '');
    next if $tpl !~ $french || $tpl =~ /\{\{|\}\}|\{\d/ || $tpl !~ /[a-zà-ÿ]{3}/;
    my @pos = split_args($rest);
    my @args;
    my $ok = 1;
    (my $key = $tpl) =~ s/\{([^{}]*)\}/
      my $p = $1;
      if ($p =~ m{^([A-Za-z_][A-Za-z0-9_]*)?(?::(.*))?$}) {
        my ($name, $spec) = ($1, $2);
        if (defined $name) { push @args, "&format!(\"{$p}\")" }
        else {
          my $a = shift @pos; $ok = 0 unless defined $a;
          push @args, defined $spec && $spec ne '' ? "&format!(\"{:$spec}\", $a)" : "&($a)" if defined $a;
        }
      } else { $ok = 0 }
      '{}'
    /ge;
    next unless $ok && !@pos;
    my $call = "tf(\"$key\", &[" . join(', ', @args) . "])";
    substr($s, $start, $i + 1 - $start) = $call;
    pos($s) = $start + length $call;
    $n++;
  }
  next unless $n;
  unless ($s =~ /use \Q$import\E;/) {
    $s =~ s/^(use [^\n]*;\n)/$1use $import;\n/m or $s = "use $import;\n" . $s;
  }
  open my $o, '>:utf8', $f or die; print $o $s; close $o;
  printf "%-40s %4d\n", $f, $n;
  $total += $n;
}
print "total converted: $total\n";
