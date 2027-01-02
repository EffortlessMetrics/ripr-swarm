use strict;
use warnings;
use Test::More;
use Captures;

my $issued = 0;
my $next = Captures::ticket_counter(5, \$issued);
$next->();
is($issued, 1, 'one ticket was issued');

done_testing;
