#!/usr/bin/perl
# Mutsumi: runs the per-source now-playing watcher (media_sources.m) compiled
# into MediaRemoteAdapter.framework. Like the vendored mediaremote-adapter.pl,
# it must run inside the system /usr/bin/perl: since macOS 15.4 MediaRemote
# only answers Apple-signed processes.
#
# Usage: media-sources.pl FRAMEWORK_PATH
#   Prints one JSON line per change in the list of now-playing sources and
#   exits when its parent process does.

use strict;
use warnings;
use DynaLoader;
use File::Basename;
use File::Spec;

sub fail {
  my ($error) = @_;
  print STDERR "$error\n";
  exit 1;
}

my $framework_path = shift @ARGV or fail "Framework path not provided";
fail "Too many arguments" if @ARGV;

my $name = File::Basename::basename($framework_path);
fail "Provided path is not a framework: $framework_path"
  unless $name =~ s/\.framework$//;
my $binary = File::Spec->catfile($framework_path, $name);
fail "Framework not found at $binary" unless -e $binary;

my $handle = DynaLoader::dl_load_file($binary, 0)
  or fail "Failed to load framework: " . DynaLoader::dl_error();
my $symbol = DynaLoader::dl_find_symbol($handle, "mutsumi_media_sources")
  or fail "Symbol 'mutsumi_media_sources' not found in $binary";
DynaLoader::dl_install_xsub("main::sources", $symbol);
sources();
