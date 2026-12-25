static int is_prime(int n) {
    if (n < 2) return 0;
    int d = 2;
    while (d * d <= n) { if (n % d == 0) return 0; d = d + 1; }
    return 1;
}
int main(void) {
    int i = 2, count = 0;
    while (i < 60000) { count = count + is_prime(i); i = i + 1; }
    return count == 6057 ? 0 : 1;
}
