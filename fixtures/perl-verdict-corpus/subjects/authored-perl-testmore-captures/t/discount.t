use strict;
use warnings;
use Test::More;
use Captures;

my $apply = Captures::discount(5);
is(ref($apply), 'CODE', 'discount is a callback');

done_testing;
