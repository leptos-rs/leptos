@check_pr_5016
Feature: Check that PR 5016 does not regress

	Scenario: A form control is empty after its prop:value is removed
		Given I load the path /5016
		When I wait 500ms
		And I click the button read
		Then I see result has the text [hello]
		When I click the button clear
		And I click the button read
		Then I see result has the text []
