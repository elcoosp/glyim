static int steps(int n) {
    int x = n, c = 0;
    while (x != 1) { if (x % 2 == 0) x = x / 2; else x = 3 * x + 1; c = c + 1; }
    return c;
}
int main(void) {
    int i = 1, sum = 0;
    while (i <= 6000) { sum = (sum + steps(i)) % 1000003; i = i + 1; }
    return sum == 475716 ? 0 : 1;
}
