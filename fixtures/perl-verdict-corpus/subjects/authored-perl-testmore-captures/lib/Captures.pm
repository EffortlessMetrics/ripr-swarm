package Captures;

use strict;
use warnings;

sub running_total {
    my ($start) = @_;
    my $total = $start;
    return sub {
        my ($deposit) = @_;
        $total += $deposit;
        return $total;
    };
}

sub adder {
    my ($start) = @_;
    my $offset = $start;
    return sub {
        my ($input) = @_;
        return $input + $offset;
    };
}

sub reading {
    my ($start) = @_;
    my $value = $start;
    return sub {
        return $value;
    };
}

sub ticket_counter {
    my ($start, $issued) = @_;
    my $next = $start;
    return sub {
        ++$$issued;
        return $next++;
    };
}

sub discount {
    my ($start) = @_;
    my $amount = $start;
    return sub {
        my ($price) = @_;
        return $price - $amount;
    };
}

sub scale {
    my ($start) = @_;
    my $factor = $start;
    return sub {
        my ($input) = @_;
        return $input * $factor;
    };
}

1;
